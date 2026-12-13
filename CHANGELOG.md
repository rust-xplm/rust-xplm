# Changelog

## Unreleased

* Added `xplm::panel` (requires `xplm440`): X-Plane's 4.4 panel-graphics toolkit as a drawing
  surface that cannot be held wrongly. `GraphicsContext` is the surface and carries every command on
  it - the 13 vector primitives (lines, line strips, line loops, polygons and quad strips, in their
  plain, per-vertex-color and stippled forms, with a line width spelled `Option<f32>` instead of
  X-Plane's two entry points). `GraphicsTransform` is a scoped change to the state that surface
  draws with, and it draws nothing itself: the translate, scale, rotate and clip verbs record, and
  `perform` pushes, replays in recorded order, runs a closure and pops - so a `NaN` offset or a zero
  scale factor is refused where it was written, a scope never performed issues no call, and a
  panicking closure still leaves both SDK stacks balanced. Neither type has a public constructor,
  which is the enforcement: X-Plane issues the only surfaces there are and lends one to a draw hook,
  so painting from a flight loop or after the plugin stops does not compile, and X-Plane's rotation
  rule - no routine needing an axis-aligned rectangle while a rotation is in effect - is a marker
  rather than a check, because `rotate` yields a `Rotated` scope in which the clip commands are not
  part of the type. Also here: `Color` (wrapping the thread-safe `XPLMMakeColor`, with ABGR named
  constants and `to_rgba_bytes` for buffers wanting R,G,B,A order), `Vertex` and `VertexColor`
  layout-asserted against the SDK's structs, the `Rotation`/`Phase`/`ClipTarget` markers,
  `TransformError`, and the line-cap pair - there is no line-cap getter, so `line_cap()` answers
  from the documented callback default and a scope that changes the cap leaves it as it found it.
* Added `xplm::panel::Font`, with `CharSet`, `Justification`, `FontMetrics`, `TextDrawParams` and
  the module's `Error` (requires `xplm440`): panel-graphics text, built and measured without a
  surface and painted with one. `Font` owns the handle `XPLMCreateFont` answers plus the TrueType
  faces added to it, released in `Drop`, and is deliberately not `Clone`: nothing inside X-Plane
  refcounts a font handle, so a second owner would be a second destroy and a set of dangling copies.
  `TextDrawParams` - font, color and size, the three that travel together through a styled section -
  holds it in an `Rc` for the same reason. Creation answers `Result` because an opaque handle can
  come back null, and `add_face` because a path that cannot be encoded and a file X-Plane declined
  are two bugs with two different fixes; a declined face leaves the font exactly as it was, which is
  what makes X-Plane's "try another path" advice safe to follow. `metrics`, `measure`, `line_count`,
  `fit_forward` and `fit_reverse` take no surface, so a box can be laid out before the first frame,
  and the counts come back as `usize` - they index the very string they were measured from. The four
  draws are methods on the surface: plain, fixed-spacing for readouts whose digits must not shift,
  word-wrapped, and rotated, which turns the string rather than the coordinate system and so is
  legal from a surface that still has its clip commands. They answer `Result` for one reason - a
  string with an interior NUL cannot reach X-Plane at all, and a measurement that silently stopped
  at one mis-sizes the box around it. The module's `Error` arrives with the four variants this half
  can report: `Failed { call }` for a creator that answered a null handle, `InvalidString` wherever
  a string crosses, `FaceLoadFailed`, and `TooLarge` for a wrap box that will not fit a `c_int`.
* Added `xplm::panel::TextureAtlas`, with `Unbaked`, `Baked`, `TextureAtlasBaked`, `AtlasState`,
  `ImageIndex`, `grid_cell`, `ImagePlacement`, `TextureVertex`, `TextureSource` and two more `Error`
  variants (requires `xplm440`): images packed into one GPU texture, and five ways to draw one of
  them. An atlas is either being filled or baked; X-Plane states which half each routine belongs to,
  and defines **no return value** for a call made on the wrong side of that line, so there is
  nothing to inspect at the call and the two halves are two types instead: `TextureAtlas` takes
  images, `bake` consumes it and answers `TextureAtlasBaked`, and a draw command accepts nothing
  else. The four adds are the file form, the file-set form and the two raw-pixel forms, and each
  answers the `ImageIndex` X-Plane assigned - its documented `-1` becomes `Err(ImageLoadFailed)`, so
  the negative half of the `c_int` stops existing here. Dimensions and cell counts go the other way
  and are `NonZeroU32`, refused with `TooLarge` rather than wrapped when they will not fit a
  positive `c_int`, and an added image's size comes back as `Option<Size<NonZeroU32>>`: X-Plane
  answers nothing defined for an index it never handed out, so `Option` carries that and the nonzero
  type carries the rest - legal before the bake as well as after it, because "packing an atlas never
  resizes your images". `grid_cell` is X-Plane's `index + y * inCellsX + x` written once, with the
  arithmetic saturating rather than wrapping into a plausible low index. The raw-pixel adds own a
  precondition of their own: the entry points take a pointer and dimensions and no length, so
  `rgba.len()` is checked against `width * height * 4` before X-Plane is given anything and a
  mismatch answers `Err(BufferSizeMismatch)` naming the dimensions and both byte counts - a short
  buffer is an out-of-bounds read inside the simulator rather than a rejected call, and it is the
  one precondition here that could not be reported afterwards. The five draws - native size, filled,
  9-slice, scaled about a pivot inside the image, and onto a triangle-strip mesh - are methods on
  the surface and take the atlas in an `Rc`, because keeping a handle X-Plane cannot hold for you is
  the plugin's job; the tint is multiplied, so `Color::WHITE` is no tinting, and a mesh's texture
  coordinates are per image and never per sheet, which is what lets one `TextureVertex` array serve
  the atlas and the simulator's own textures alike. `TextureSource` is that second half: the weather
  radar displays, with no handle to create, nothing to load and nothing to keep alive, drawn into a
  rectangle or onto the same mesh - and silently skipped on an aircraft that has no such hardware,
  which is a reason to draw a placeholder underneath rather than an error to handle.
* Added `xplm::panel::MaskSetup` and the three stencil commands on a surface (requires
  `xplm440`): clipping drawing to a shape instead of to a rectangle. `setup_stencil_mask` records
  a mask from the shapes its closure paints and hands back what the closure returned,
  `use_stencil_mask` selects one - `(0, 0)` stops clipping - and `clear_stencil_mask` erases all
  eight. `Begin`/`End` is a pair, so it is one scoped call whose window closes on the way out
  whether the closure leaves by value, by `?` or by panic, because an SDK left in setup mode marks
  every later plugin's drawing on the stencil instead of the screen. Inside the window the closure
  paints on a surface in the `MaskSetup` phase, and three documented rules become unwritable
  because of it: selecting or erasing a mask mid-pair, both of which ask for `Drawing` instead; a
  scissor inside a window, since nothing is being clipped to the screen while geometry marks a bit
  and so `ClipTarget` excludes `MaskSetup`; and a window inside a window. Marking the phase is the
  only thing that changes about the value, so the closure's surface is the same surface with its
  marker restated - this module's one pointer cast, guarded by `const` assertions comparing every
  instantiation's size, alignment and each state field's offset, because a phase change that was
  not layout-preserving would be a silent hole in every rule above and that is worth proving
  rather than reasoning about. Both arguments are `u8`, so X-Plane's "must be in the range 0 to
  255 ... out-of-range values are not truncated for you" stops existing at the boundary, and the
  rule `u8` cannot carry - every bit set in `bits` must also be set in `mask` - is a debug
  assertion, since X-Plane answers a broken pair by logging it and ignoring the call, and
  panicking a release build over a mistake the simulator was going to shrug at is the harsher of
  the two outcomes. Two of the three commands state that stencil testing must be off and neither
  can be asked whether it is, so the surface keeps the selection it made exactly as it keeps the
  line cap: a window clears a selection before it opens, `EndSetup` really does end the test, and a
  scope that selected a mask puts back what it inherited - four calls in the log for a rule with no
  way to query it, and none of them in the plugin's way. And nothing here asks for an unrotated
  surface: X-Plane's list of calls a rotation forbids is enumerated and the stencil is not on
  it, which is the case the feature exists for - a turned needle, clipped to a shape - so
  `panel_g1000` records its dial's round face into one bit and draws the horizon through it.
* Split avionics' draw hooks by content type, so a panel-graphics device can never be handed
  an OpenGL callback (breaking, on the unreleased 4.4 surface). `ScreenDraw` and
  `BuiltinDraw` are now documented as what they always were - the OpenGL-content hooks - and
  the panel-graphics pair is new: `PanelDraw` (`panel_draw`, `panel_bezel_draw`,
  `brightness`) for a device this plugin created, and `BuiltinPanelDraw`
  (`panel_before_draw`, `panel_after_draw`) around a built-in one, each handed a
  `GraphicsContext` to paint into rather than nothing, with `PanelDelegate` and
  `BuiltinPanelDelegate` as their combination traits.
  `Avionics::create_panel_graphics` and `Avionics::customize_panel_graphics` now take them,
  which makes "this device draws with panel graphics" a fact about the trait a delegate
  implements instead of an `Option` every panel hook would have to unwrap. Input is
  untouched: X-Plane's nine pointer and keyboard slots say nothing about a screen's renderer,
  so `DeviceInput` serves both content types from the same callbacks.
* Added the `panel_g1000` example plugin (requires `xplm440`), which creates a device drawn
  entirely with panel graphics - a case, a clipped horizon, a needle rotated about the
  instrument's centre, a gradient scale, and labels - and so shows the one ordering the
  rotation rule imposes: the clipped instrument is drawn before the needle turns, not after.
  Its text half shows the two shapes a delegate needs around labels: faces offered in fallback
  order at start-up, and every fallible call collected in one `draw_body` whose error the hook
  reports at its own boundary, because `panel_draw` answers `()` and a `?` inside it has
  nowhere to go.

* Changed the `command` module to hold and hand out its command references as
  `command::CommandRef` - a public alias for `NonNull<c_void>` - rather than a raw `XPLMCommandRef`,
  and added `OwnedCommand::id` next to it. Breaking for a plugin that called `Command::id` and
  passed the result straight to X-Plane: it now takes `.as_ptr()`, and it cannot be null - the sort
  of change this cycle spends a major version on. A null was X-Plane's "no command of that name",
  and nothing in the type said so, which left every call in the module - and every caller of `id()`
  - holding a pointer whose one check had already been forgotten. `XPLMCreateCommand` now refuses a
  null answer as the new `CommandCreateError::CreateFailed`, since a type that cannot store one has
  to answer for it somehow and `unwrap` in a simulator is not an answer; the two types that keep a
  reference only to unregister against it moved with them. A reference outlives the handle that
  found or made it, which is exactly what lets one be a panel touch zone's payload with no borrow
  and no lifetime - and why `OwnedCommand::id` is worth having: a plugin's own command is a zone
  target like any other, and no longer needs to be looked up by name to be fired.
* Added `xplm::panel::TouchZone`, `TouchZoneKind`, `TouchEvent`, `MouseButton`,
  `TouchHandler` and `GraphicsContext::accumulate_touch_zone`, with
  `Avionics::set_touch_handler` and `Avionics::clear_touch_handler` (requires `xplm440`): the
  regions of a panel that answer to a click. A zone is declared during a draw callback with the
  same rectangle the button it covers was drawn with - X-Plane puts it through the transform, and
  runs it back the other way, so a handler receives the numbers the drawing used and neither side
  needs the device's geometry - and the call answers whether the zone is being held, which is the
  only way a panel gets a pressed state. Both rules X-Plane states about zones are marker facts
  rather than checks: the call is on the enumerated list of calls a rotation forbids ("an
  axis-aligned rectangle cannot describe a rotated graphic"), and a zone is per-frame interaction
  rather than drawing, so the method needs a `Drawing` surface and a rotated scope has no zones at
  all. `TouchZoneKind` is an enum because the spec's two payload fields are each documented as
  belonging to exactly one response type, which makes the flat shape's four wrong combinations -
  and a later reader treating an ignored field as meaningful - untypable. The command a zone fires
  is a `CommandRef` rather than a borrow of something, because X-Plane keeps a command for the life
  of the simulator: drop the `Command` that found it, or unregister every handler from it, and
  the handle is inert rather than gone. A handler is registered on the device and lives in the
  device, which is why setting one takes `&self` like every other setter here: the boxed closure
  sits at one address, X-Plane is handed the new one before the old one is released, and a device
  being dropped unregisters before it is destroyed - so no slot the simulator could still hold is
  ever aimed at memory this crate freed. The registration is reference counted, and counted again
  for the length of each call, which is what makes it sound for a handler to clear or replace
  itself from inside the event it is handling. A status or button number outside what X-Plane names
  delivers no event rather than the nearest variant, as every other callback here already does.
  The pair exists only on the two handles whose draw hooks are handed a panel-graphics surface:
  `XPLMWindowSetTouchEventHandler` is the window equivalent, and this crate creates its windows as
  OpenGL content, so nothing a window of ours draws could produce a zone to deliver - that half
  waits on a panel-graphics window. `panel_g1000` puts a button in its bottom margin, darkens it
  from the answer, and has its handler fire the plugin's own command rather than reach back for
  the device the handler lives in.
* Added `xplm::panel::RetainedDrawing`, `RecordingError`, `PlaceUnrotated`, `Anywhere`,
  `ReplayMarker` and `ReplayableAt`, plus the `Recording` phase (requires `xplm440`): commands are
  recorded once and replayed as a single `draw_retained` call. Two of them take a body that returns
  nothing - `record` and `record_rotatable` - and two take a body that can fail and carry its error
  out unwrapped - `try_record` and `try_record_rotatable`. `record` and `try_record` leave the clip
  commands available to the body and return a `RetainedDrawing<PlaceUnrotated>`, replayable only
  where no rotation is in effect; the two rotatable forms remove them and return a
  `RetainedDrawing<Anywhere>`, replayable anywhere. `draw_retained` checks the marker against the
  surface, so replaying needs no error case, and a recording that may contain something axis-aligned
  cannot be drawn under a rotation. `PlaceUnrotated` uses the same word as the surface's `Unrotated`
  marker, so a refusal names both halves: `PlaceUnrotated: ReplayableAt<Rotated>`. The plain forms
  answer `RecordingError<Infallible>`, whose `ClosureFailed` arm is never constructed; the `try_`
  forms
  answer `RecordingError<E>`, which carries the plugin's own error and is reachable from `source()`.
  Nesting recording sessions is the only run-time check, because recording takes no surface that
  could see it: a nested call returns `RecordingNested` without starting a session, and its body
  never runs. A guard ends the session when a body fails or panics. A recording also keeps one
  reference per distinct font and atlas its body drew with: X-Plane makes destroying a resource a
  recording refers to undefined behavior, so the plugin no longer has to order the two, and a
  resource-taking draw outside a recording still clones nothing.

* Added `xplm::panel::SvtDisplay`, with `SvtFeatures`, `SvtOptions`, `SvtCustomData`, `SimSide`
  and `HsiSource` (requires `xplm440`): X-Plane's synthetic-vision scene, drawn into a panel
  rectangle by `GraphicsContext::draw_svt`. A display is created while the plugin starts up,
  where it begins loading terrain tiles for the current aircraft position, and is released by
  `Drop`; each one loads its own tiles, so a pilot-side and a copilot-side view can run at
  different scales off one aircraft. Drawing is a method on the surface rather than on the
  display, because X-Plane requires it inside a drawing callback, and it is gated on `Unrotated`
  and `ClipTarget` together: the call clips itself to an axis-aligned rectangle, which X-Plane
  forbids while a rotation is in effect, and being recordable is what lets a view be captured
  into a `RetainedDrawing` - which then asks for a rotation-free replay site. Which layers are
  drawn is a property of the call and not of the display, so `SvtFeatures` is a bit-flag newtype
  with `|`, `&` and `contains`, plus a build-time assertion that `ALL` is still the union of the
  eight flags it stands for. A scale that is not a finite number above zero is refused before
  the call, because the alternative is a display that shows nothing and reports nothing; the
  null an `XPLMCreateSVTDisplay` can answer is `Error::Failed`, and `Error::BadScale` is the new
  variant in `panel::Error`. `SvtCustomData` replaces the simulator's state for one call, and
  X-Plane gives no way to keep an individual value, so the parameter is `Option<SvtCustomData>`
  and a defaulted block means level flight at mean sea level on Nav 1 rather than no override at
  all. Its `HsiSource` is the only value set here that X-Plane does not publish: the field is
  named without values, so the four numbers come from `HSI_source_select_pilot`'s entry in the
  simulator's own `DataRefs.txt`, where the same four names and numbers appear six times.

* Added `geometry::GeoPos2<L>`, the latitude/longitude pair for the APIs that trade a place with
  no elevation attached - a map projection, a waypoint, a click turned back into a position on the
  ground. `GeoPos3` is the triple, and elevation is what its `E` parameter carries, so the
  alternative to a second type was a caller inventing an elevation to name a place. Like the other
  shared geometry types it is generic over its component type - one parameter rather than
  `GeoPos3`'s two, because latitude and longitude are the same quantity - and it has the
  conversions they have: `From` a `(lat, lon)` tuple and `into_tuple` back, lossless `f32` to
  `f64` widening, narrowing back through a fallible `TryFrom` (`GeoPos2PrecisionError`) that
  refuses only what an `f32` cannot represent rather than what is not a place on earth, and with
  `uom_conv` a `GeoPos2<Angle<SI<V>, V>>` in both directions, read and written in degrees.

* Added `xplm::panel::MapDisplay`, with `MapDrawInfo`, `MapLayers`, `MapOverlay`, `MapOptions`,
  `MapCustomData`, `MapRose`, `MapOrientation` and `EgpwsStyle` (requires `xplm440`): X-Plane's
  base map for a navigation display, drawn into a plugin's own avionics panel by
  `GraphicsContext::draw_map`, with the four queries that place symbology on it. X-Plane's
  `layers` is one bit field for nine layers and it warns that not all of them can be combined,
  so the four that share the picture slot - NEXRAD, cloud tops, false-color IR and the EGPWS
  overlay - are `MapOverlay`, where one is the most a view can carry, and the other five, which
  X-Plane says may be OR'd, stay `MapLayers`. `MapOrientation::Custom` carries the heading
  X-Plane reads for it, so the orientation and the rotation it selects are one value and not two
  that can disagree. `project`, `unproject`, `scale_meter` and `north_heading` are methods on
  the display rather than on the surface, because X-Plane says they need no drawing callback and
  are "equally valid from a click handler or a flight loop"; `map_terrain_altitudes` is a
  surface method, because that one is documented as reading what the last EGPWS draw showed. A
  place travels as `GeoPos2`, from the commit before: `project` takes one, `unproject` answers
  one, and so is the datum X-Plane keeps in two floats. Every query takes the same `MapDrawInfo`
  and the same overrides as the draw it belongs to, which is what X-Plane asks for and the
  reason both halves are cheap to keep in step. The pair that sets the scale - X-Plane's rose
  radius and its range in nautical miles - is `MapRose`, built through a constructor that
  refuses a zero, a negative or a non-finite half, because either half at zero leaves the
  world-to-panel conversion nothing to divide by and a draw call has nothing to report back
  with; `Error::BadRose` is the answer. `MapCustomData` has no `Default` for the same reason:
  every field of a map view is the plugin's decision about what to show, and the ones that place
  and scale it have no value worth defaulting to. Two answers turn X-Plane's sentinel into
  `None` and one does not: a scale of zero and a failed `project` or `unproject` can only mean
  no answer, while a north heading of zero is also the honest answer for a north-up map, so
  reporting it as unloaded would be wrong half the time. Only X-Plane's documented 1 counts as
  an answer, so a code this crate was not told about is none. Drawing obeys the same rule as a
  synthetic-vision view - the map clips itself to an axis-aligned rectangle - so `draw_map` is
  gated `Unrotated` and `ClipTarget` together, available in a recording and not under a
  rotation.

* Added `xplm::panel::PanelTexture`, with `Mesh`, `DrawCall` and `GraphicsContext::draw_calls`
  (requires `xplm440`): X-Plane's textured indexed triangle batch, laid out the way Dear ImGui
  builds a frame, so an `ImDrawData` reaches a panel-graphics device with no conversion step. A
  `Mesh` is the vertex and index pair. Both counts X-Plane reads come from the slice lengths, so
  the C struct cannot disagree with the buffers it points at, and a vertex slice that is not a
  whole number of the five floats each vertex is answers `Error::MeshNotStrided`. A `DrawCall`
  says which indices to use, under which clip rectangle, with which texture. Its texture is an
  `Rc<PanelTexture>`: X-Plane accepts no other handle for a batch - an atlas reference "is
  undefined behavior, not a no-op" - and a recording keeps the textures it drew with, as it does
  fonts and atlases. The three offsets are `u32`, because a negative one is outside the buffer
  by definition and zero is documented as no output, and they cross to C checked, so an absurd
  value answers `Error::TooLarge`. `draw_calls` checks every batch before dispatching any of
  them: the index window has to lie inside the mesh, and the count has to be a multiple of
  three. One bad batch refuses the call and nothing is drawn, because a frame with a hole in it
  reads as a bug in the plugin's own drawing; `Error::BatchOutOfRange` and
  `Error::BatchNotTriangles` name the batch and both numbers. The index values themselves are
  scanned only in a debug build, which panics naming the batch, the index and the count; a
  release build will not pay for the scan, so the GPU fetches them unchecked and that is what
  `unsafe` is for. `PanelTexture` takes RGBA8 with the same buffer-length rule as the raw-pixel
  atlas adds, so a mismatch is refused before X-Plane is reached. Drawing follows the rule a
  synthetic-vision view and a map follow: every batch carries its own scissor, so `draw_calls`
  needs `Unrotated` and `ClipTarget` together - drawable, recordable, not available under a
  rotation.

* Split windows by content type, the way 4.4 splits a device's screen. `Window::new_opengl`,
  `Window::new_panel_graphics` and `Window::new_browser` take `OpenGLWindowDelegate`,
  `PanelGraphicsWindowDelegate` and `BrowserWindowDelegate`, and answer
  `Result<WindowRef, window::Error>` instead of a handle whatever happened. The latter two
  constructors require `xplm440`, and each trait declares only the drawing its content type has:
  classic OpenGL calls, a `GraphicsContext` lent by `panel_drawing`, or for a web view no draw
  method at all - X-Plane paints the page and ignores a draw callback for that content type, so a
  window can now be built without claiming to paint pixels it will never be asked about. Which
  callbacks X-Plane is offered comes from the same enum, so the content type, the draw slot and the
  two page slots cannot disagree. A delegate implements one of the three for its drawing and
  `WindowEvents` for its input (except for browser windows, which cannot intercept user input),
  because X-Plane's pointer and keyboard slots say nothing about how a window is drawn. Mouse,
  right-mouse and wheel hooks answer `EventDisposition` rather than the legacy `bool`, whose
  meaning is the opposite of X-Plane's "return true to consume", so that inversion now happens
  in one adapter instead of at every call site. `window::Error` is new, with `CreateWindowFailed`,
  `Nul`, `NotABrowser` and `AddJsError`.
* Added the browser half of `Window`, so a web page can be a plugin window and not only a cockpit
  device: `Window::set_url`, `Window::refresh`, `Window::inject_script` and
  `Window::add_js_function`, all taking `&self` and answering `Result<(), window::Error>`, plus
  `page_finished` and `page_failed` on `BrowserWindowDelegate`. A finished load is not a success
  guarantee - an HTTP 404 renders a page and finishes - so `page_failed` is the one to act on, and
  its description is an `Option<&str>` because X-Plane says it may be absent.
  `add_js_function("altitude", |window, json| ...)` registers `xplane.altitude(arg)` on that
  window, keeping one closure per name the way a device does, since X-Plane's callback does not say
  which name the page called. The `xplane.*` namespace is per window, so two windows may each
  register the same name. That registration machinery is now `xplm::js`, shared with avionics
  devices: `js::Error` carries the refusals - `InvalidJsFunctionName` for a name no page can write,
  under the rules the device path already had, and `JsFunctionNameTaken` for a repeat on the same
  window - and `js::return_json` is the crate's only call to `XPLMReturnString`, which is the one
  pointer kind a browser callback may return. A handler's answer is copied and checked for interior
  NUL bytes there, so an unsendable answer becomes a log line and `null` rather than a pointer
  X-Plane rejects. All four browser calls, on windows and on devices alike, check the thread that
  created the handle in debug builds, which is this crate's guard for X-Plane's "main thread only"
  rule.
* Deprecated `Window::new` and `Window::new_custom` in favour of `Window::new_opengl`, which names
  the layer and decorations that those two either fixed or passed by position. `WindowDelegate`
  stays the legacy `bool` API and an adapter wraps it, so an existing plugin compiles unchanged. One
  behavior change comes with them: when X-Plane refuses a window, 0.4.6 returned a handle to a
  window that did not exist and every later call on it did nothing, whereas these two now panic.
  Both say so in their docs, in a `# Panics` section and in the deprecation note, and the
  constructors that answer `Result` are how to keep control.
* Added unit tests for the `window` module, in `window/tests.rs` and `window/tests/browser.rs`,
  following the `avionics` test harness. Each callback is driven through the function pointer
  `XPLMCreateWindowEx` received rather than by calling the Rust function, so the recorded assertions
  cover the creation struct, which slots a content type installs and which it leaves null, the
  delegate each callback reaches, what X-Plane is answered, the null-`refcon` paths, the legacy
  adapter's polarity in both directions, and the handle a `xplane.*` registration is made on. The
  `xplm440` half adds the page hooks' argument decoding, `NotABrowser` from all four browser calls,
  name refusal and per-window namespaces, the main-thread guard's message for each call, and a
  delegate that uses the browser methods from inside a page hook - the call that used to abort the
  process. `window`, `js` and `utils` now deny `unsafe_op_in_unsafe_fn`, as `avionics` and `panel`
  do.

* Added `Avionics::set_mapped_to_vr`, `Avionics::is_mapped_to_vr` and `Avionics::bind_to`: the
  two things 4.4 lets a device this plugin created do that it will not do for X-Plane's own
  devices. One is to put the device's popup in a VR floating window, at the sizes it was created
  with and mutually exclusive with popping it out in both directions; the mapping is read back
  from X-Plane rather than remembered here, so a request that went nowhere because no headset is
  running shows up as that rather than as a claim. The other is to draw the device's screen on a
  scenery object, which puts it in the 3-D world: every instance drawn from that object shows the
  device, and the object matches it by id string - the pairing between an `ATTR_cockpit_device`
  directive and a Rust string literal is reported as
  `Error::NoMatchingObjectScreen`, naming both, rather than being left as a black screen.
  `bind_to` hands back an `ObjectBinding` guard, which owns a reference to each side of the pair:
  it can be stored next to the handle it belongs to and released from anywhere, it keeps the
  device alive until every binding on it is gone, and dropping it is what takes the device off
  the object - there is no unbind call, because a binding either has a guard or is not there. It
  cannot be sent to another thread, which is how the main-thread rule this API carries gets
  enforced instead of merely stated, and it asks for the handle in an `Rc`, the same sharing the
  instancing API already asks for with its objects. Neither method exists on a handle for a
  built-in device, since X-Plane refuses both for one, and all of this needs `xplm440`.
* Added the `avionics_gauge` example plugin, which creates a device that repaints on demand,
  draws a readout on it, takes a click on its screen and toggles its popup from a command -
  including the `needs_drawing` call an on-demand device waits for. On an `xplm440` build it maps
  the popup to VR and tries to bind the device to a scenery object, logging what X-Plane said
  either way, since both depend on a headset and an `.obj` that a plugin has to bring itself.
* Added the `avionics_browser` example plugin (requires `xplm440`), which creates a web-view
  device on a page of its own, answers that page's `xplane.altitude()` and `xplane.log()` calls
  from closures, and reloads the page from a command.

* Added `Browser`, a cockpit device whose screen is a web page, and
  `Avionics::create_browser` to make one. X-Plane renders the page and the page takes the
  pointer and keyboard, so a web view has no draw or input hooks and no `needs_drawing`; what
  it has instead is `BrowserLoad` - the page's load-finished and load-failed callbacks -
  plus `set_url`, `refresh`, `inject_script` and `add_js_function` on the handle. A page's
  `xplane.<name>(json)` call runs the closure registered for that name, so
  `add_js_function("altitude", |avionics, json| ...)` is all a plugin writes, and it never has
  to work out which name the page used - X-Plane's own callback does not say. This crate owns
  those closures and drops them with the device. `BrowserCreateOptions` carries a starting url
  and nothing about drawing, because a device whose screen this plugin does not paint has no
  repainting or brightness to decide. `add_js_function` refuses a name that is not a JavaScript
  identifier - which is how a page reaches it, as `xplane.<name>(arg)`, so any alphabet is fine
  and keywords are too, while `__proto__` is not - and a name that device already registered, both
  before anything is sent,
  since X-Plane's only answer to either is a line in Log.txt. A web view is something a
  device is created as, never something an existing one is customized into, and asking for
  one on a built-in or borrowed handle does not compile. Like any created device it is
  destroyed when its handle is released, and it needs `xplm440`.
* Added `PanelGraphics`, the 4.4 panel-graphics renderer as a content choice, with
  `Avionics::customize_panel_graphics` and `Avionics::create_panel_graphics` beside the
  OpenGL ones. They are the same registration and the same device in every other respect -
  same two draw passes, same nine input slots, same delegate traits, same
  `ScreenCreateOptions`, same `needs_drawing`, same release - and differ in the one int
  that tells X-Plane how to composite the screen. A plugin can therefore move a device
  between the OpenGL bridge and panel graphics by changing the constructor call and the
  drawing its delegate does, which is what keeping one options struct for both is for.
  Panel-graphics content exists only on an `xplm440` build; below that the only screen a
  handle can choose to draw is OpenGL's.
* Added `DeviceId::Mcdu3`, X-Plane's third Airbus MCDU, which the SDK did not enumerate
  until 4.3 and which is therefore numbered 24 rather than following the pilot's and
  copilot's units. `DeviceId::ALL` includes it on an `xplm430` build and leaves it out
  below that, because a device the compiled features cannot name is not a device a handle
  can exist for; reading an id back from a callback on a pre-4.3 build reports it as
  unknown for the same reason.
* Added `Avionics::create_gl`, which makes a cockpit device of the plugin's own instead of
  drawing over one of X-Plane's. `ScreenCreateOptions` says how big its screen and bezel
  are (`geometry::Size` is new for extents X-Plane measures rather than places), what id
  and name it is registered under, whether X-Plane should ask it to repaint every frame or
  only when the handle says so with `needs_drawing`, and whether the screen's brightness is
  the simulator's decision or the plugin's. `ScreenDraw` paints the screen and the bezel,
  and `DeviceInput` answers the device's pointer and keyboard as for any other handle. A
  created device is known by the id string an aircraft's OBJ file must reference, so
  `device_id()` and `device_name()` stand where `device()` does: asking a created handle
  for a `DeviceId`, a built-in one for a string, or either of them for `needs_drawing` does
  not compile. `create_gl` refuses an id that breaks X-Plane's rules before making the
  call, because X-Plane accepts anything and a bad id surfaces as a device no cockpit can
  display. Releasing a created handle destroys the device - the one provenance that does.
* Extended the `avionics` module with the pointer's side of a customization. A delegate
  now implements `DeviceInput` as well, whose nine hooks are X-Plane's input callbacks for
  a device: clicks on its screen and on its bezel, left button and right, the wheel over
  each, the cursor over each, and keystrokes while the popup has keyboard focus. Each
  answers with `EventDisposition`, `Consume` or `Propagate`, because the SDK spells that
  "return true to consume" - the reverse of what this crate's window delegates return, so
  a bool here would quietly invert for anyone moving handling code between the two. Every
  hook has a default and every default is what a null callback means to X-Plane, so a
  customization registers all nine unconditionally and a delegate that handles no input
  implements `DeviceInput` without overriding anything and changes nothing; asking for
  neither draw pass is now a real input-only customization. The pair of traits
  `customize_gl` takes is named by `BuiltinDelegate`, blanket-implemented like
  `AvionicsDelegate`. Keystrokes arrive decoded as `window`'s `KeyEvent`, plus the flag
  that says this is the last one before X-Plane takes the keyboard back - a plugin window
  never sees that one - and positions are the device's own, so `MouseEvent` and
  `ScrollEvent` now say their space is whichever callback delivered them.
* Extended the `avionics` module with customization of a built-in device's drawing.
  `Avionics::customize_gl` takes a `CustomizeOptions` - which device, and whether to
  draw before X-Plane, after it, or both - and a delegate implementing `BuiltinDraw`,
  and returns `Avionics<SimCustomized, OpenGl>`: the same handle for the same device a
  borrowed one is, plus live draw hooks. `before_draw` answers with a `BeforeDraw`, so
  "draw underneath X-Plane and let it render on top", "draw on top", and "X-Plane
  draws nothing this frame" are named choices rather than a `false` whose polarity has
  to be looked up; `after_draw` returns nothing, because the SDK documents that pass's
  return value as ignored. Releasing the handle unregisters those callbacks and nothing
  else - the device stays X-Plane's, and a second customization of the same device is
  `Error::AlreadyCustomized`. Which callback slots are filled follows from the options
  and from what the delegate can do, so a handle whose delegate only draws has no input
  callback registered for it. `AvionicsDelegate` is blanket-implemented, so authoring a
  delegate is the one `impl` for the hooks it handles, and `DeviceId::ALL` publishes the
  list of built-in devices a plugin would otherwise hard-code.
* Added the `avionics` module wrapping `XPLMDisplay.h`'s cockpit devices, starting
  with the handles that drive a built-in device. A handle is
  `Avionics<Ownership, Content>`: the first marker says who owns the device -
  `SimOwned` registered nothing and releasing it calls nothing, `SimCustomized`
  releases the callbacks it registered, `Created` destroys the device - and the
  second says how its screen is drawn. Both are sealed, so a plugin cannot add a
  fourth provenance and with it a fourth drop behaviour, and the SDK's rule that
  `XPLMDestroyAvionics` is for created devices only stops being advice: there is no
  path from a built-in handle to it, and a created handle cannot be left
  undestroyed. Combinations the SDK forbids are not types at all, so
  `Avionics<SimOwned, OpenGl>` does not compile. `for_device` takes a `DeviceId` and
  registers nothing, `device()` says which device a handle is for, and the shared
  surface covers `is_bound`, the brightness rheostat, `bus_volts_ratio` as an
  `Option<f32>` (X-Plane's `-1` means "not bound to this aircraft", not a voltage),
  `cursor_position` as an `Option<Point<i32>>`, popup visibility, pop-out, keyboard
  focus - with `release_keyboard_focus()` a free function, because releasing focus is
  not a property of any one device - and both popup geometry pairs. Customization and
  created devices follow, each with the delegate its content type requires.
* Every RAII handle now records the thread it was created on and, in debug builds,
  panics if it is released on a different one - naming the handle and the SDK call it
  was about to make (`window::Window (XPLMDestroyWindow)`, and likewise for
  `Draw`, `Object`, `terrain::Probe`, `Instance`, `FlightLoop`, `OwnedCommand`, the
  four menu types, and `SoundChannel::stop`). Handles were already `!Send`, so safe
  code could not move one across threads; what this catches is a handle stashed behind
  `unsafe` and a callback this crate delivers arriving on an unexpected thread.
  X-Plane's own response to off-main-thread API use is a process exit with a
  `threading violation` line in Log.txt, so a Rust panic with a backtrace is the more
  useful report. Release builds are unaffected.
* Added the `weather` module wrapping `XPLMWeather.h`'s enhanced weather system.
  `weather_at_location` reads the simulated conditions at a point along with a
  `WeatherDetail` saying whether they rest on an airport-specific METAR or on the
  simulator's regional estimate - an enum rather than the SDK's bool, because the flag
  describes what the numbers are built from, not whether they are usable - and
  `metar_for_airport` returns the last METAR X-Plane downloaded as an `Option`, since
  the SDK's way of saying "there is no report" is a buffer it never wrote to and an
  empty string is not an answer a caller can test honestly. Writing goes through a
  batch: `batch` and `batch_with` (options in a `WeatherUpdateOptions`) open the SDK
  batch, hand the closure an unconstructible `WeatherUpdate` to write four setters and
  erasers through, and end the batch before returning - so the SDK's rule that a begin
  and its end share one callback cannot be broken, and there is no guard left over to
  retain and carry into a later frame. A batch nested in another joins it instead of
  sending a second pair, and a panicking closure still ends the batch. `WeatherInfo` mirrors the C struct as `WindLayer` and
  `CloudLayer` arrays plus the 4.2 temperature levels, tropopause, age, radius and
  vertical limit. Layer slots are `Option`s: the SDK's markers for an undefined layer
  - a negative wind speed, zero cloud coverage, a temperature at or below absolute
  zero - are translated on both sides of the FFI, so an absent layer is `None` rather
  than a magic number, and a default report leaves the simulator's atmosphere alone
  instead of asking for 13 levels of 0 degrees Celsius. Every conversion stamps
  `structSize` from the compiled layout. Reads and
  `WeatherInfo`'s base fields need no feature; the write path and the 4.2 fields are
  `xplm420`; `snow_coverage_pct` and the temperature sentinel are `xplm440`
* `flight_loop` gained `LoopPhase` and `FlightLoop::new_with_phase`, so a callback can
  run before the flight model instead of only after it. APIs that feed the simulation
  - the weather batch updates above, and flight initialization - ask for that phase
* Added the `weather_setter` example plugin, which toggles a custom weather report
  over an airport from a command, performing the writes in a pre-flight-loop callback
* Added the `instance` module wrapping `XPLMInstance.h` instanced drawing.
  `Instance` is an RAII handle over a registered object, created from
  `Rc<scenery::Object>` plus an `Rc<InstanceDatarefs>`: it keeps its own references
  to both, and hands them back out (`object()`, `objects()`, `datarefs()`) so more
  instances can be spawned from an existing one's parts without a second load.
  `InstanceDatarefs` builds the SDK's dataref list from any iterator of ids and is
  immutable once built, because that registration order *is* the layout of the
  float block `set_position` takes; `index_of()` and `block()` exist so callers
  never hardcode slot numbers or block lengths. `xplm420` adds
  `set_position_double` and `set_auto_shift`; `xplm440` adds `new_ex` with
  `InstanceOptions` and `InstanceObject` - several objects drawn as one rigid group
  in a chosen `CoordinateSpace` - plus `set_coordinate_space`. `CoordinateSpace`
  defaults to `World` and `InstanceOptions` derives `Default` from it, so
  `InstanceOptions { objects, datarefs, ..Default::default() }` is the usual way to
  specify a group
* Added `geometry::EulerAngles<T>`, the shared heading/pitch/roll triple that
  X-Plane passes around wherever an object is oriented. Its fields are in the order
  the rotations actually compose - heading about the frame's up axis, then pitch
  about the body's lateral axis, then roll about the body's longitudinal axis,
  positive bringing the right wing down - rather than the order the SDK's structs
  list them, and the docs carry that composition order because it is not
  commutative. Like the other shared geometry types it is generic over its
  component type, so plain floats mean degrees, `f32` widens to `f64` losslessly and
  narrows back with a fallible `TryFrom` (`EulerAnglesPrecisionError`) for the
  single-precision pose APIs, and `uom_conv` converts to and from
  `EulerAngles<Angle<SI<V>, V>>`, reading and writing degrees rather than the radians
  `uom` stores internally. `GeoPos3` also gained the `f32`-to-`f64` widening it
  already documented, so every shared type now widens and narrows the same way
* Added the `instance` example plugin, which registers one library object as two
  instances sharing a dataref set and animates both without a drawing callback
* Added the `scenery` module wrapping `XPLMScenery.h` object loading: `Object`
  is an RAII handle over X-Plane's reference-counted `.obj` files, so the
  `XPLMLoadObject`/`XPLMUnloadObject` pairing the SDK demands is automatic.
  Loads are synchronous (`Object::load`, blocking) or in the background
  (`Object::load_async`, whose callback the crate holds until delivery because
  a load cannot be cancelled). `Object` is deliberately not `Clone` - a second
  reference needs a fallible SDK call - so it is shared with `Rc` or duplicated
  with `try_clone`. `lookup_objects` expands a scenery-library virtual path into
  the `Vec<String>` of paths the library offers at a position, ready to hand to
  `Object::load`. `DrawInfo` and `DrawInfoDouble` (`xplm420`) carry the pose every
  object placement takes, as `position: Vector3<T>` plus `orientation:
  EulerAngles<T>`
* Extended the `scenery` module with the rest of `XPLMScenery.h`: `Probe`
  reports the physical scenery mesh under a point - terrain height, surface
  normal, terrain velocity and water vs land - as a typed `ProbeHit` or
  `ProbeError`, and `magnetic_variation` plus `deg_true_to_magnetic` /
  `deg_magnetic_to_true` expose X-Plane's magnetic declination
* Added `geometry::Vector3<T>`, the shared 3-D vector used by terrain probing,
  and `geometry::GeoPos3<L, E>`, the latitude/longitude/elevation triple. Both
  are generic over their component type - `Vector3` over a single type, `GeoPos3`
  over the lat/lon type and the elevation type separately - so a single-precision
  API (`Vector3<f32>`) and a double-precision one (`Vector3<f64>`) share one
  type, and both convert to and from tuples. Both widen `f32` to `f64` losslessly
  via `From` and narrow back with `TryFrom`, refusing components that `f32`
  cannot represent (`Vector3PrecisionError`, `GeoPos3PrecisionError`) instead of
  turning them into an infinity. `sound::Vector3` is now a re-export of
  `geometry::Vector3`, so `xplm::sound::Vector3` keeps working while the crate
  has a single vector type
* Added `graphics::local_to_world` and `graphics::world_to_local`, wrapping the
  SDK's `XPLMLocalToWorld`/`XPLMWorldToLocal`: X-Plane local OpenGL meters
  (`Vector3<f64>`) to latitude/longitude in decimal degrees and elevation in
  meters MSL (`GeoPos3<f64, f64>`). With the `uom_conv` feature, `GeoPos3` also
  converts to and from `uom`-typed components
  (`GeoPos3<Angle<SI<f64>, f64>, Length<SI<f64>, f64>>`)
* Added the `scenery` example plugin, which looks up a library object, loads it
  asynchronously, and probes the terrain around it
* Added the `coordinates` example plugin, which tracks the moving local origin in
  geographic coordinates and shows the local/world round trip, the fallible `f32`
  narrowing and its precision limits
* `graphics` gained a module doc plus runnable examples for both coordinate
  conversions, and the crate's rustdoc intra-doc links now resolve cleanly:
  module banners spell out links to their own items (rustdoc resolves a module
  banner from the crate root, because `lib.rs` also documents the module), and
  the feature-flag docs link to the optional dependencies the way
  `flight_config` already did
* `cargo doc --no-deps` is now warning-free on every SDK feature rung, not just
  the default one: docs compiled at a lower SDK level mention their higher-level
  functions in plain code with the required feature named (`init_flight`,
  `update_flight`, `InitError`, `DrawInfoDouble`) instead of linking to items
  that rung does not build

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
