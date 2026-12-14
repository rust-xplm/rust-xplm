//!
//! User interface geometry and 3-D/geographic coordinates
//!
//! The 2D coordinate system in X-Plane has its origin in the lower left corner of the window.
//! Its units are pixels. [More information about X-Plane's coordinate systems is available
//! here](http://www.xsquawkbox.net/xpsdk/mediawiki/ScreenCoordinates).
//!
//! The crate's 3-D APIs use the types at the bottom of this module:
//! [`Vector3`](crate::geometry::Vector3) for a position, offset or direction in
//! whatever local frame an API defines,
//! [`EulerAngles`](crate::geometry::EulerAngles) for a heading/pitch/roll
//! orientation, [`GeoPos3`](crate::geometry::GeoPos3) for a
//! latitude/longitude/elevation triple, and
//! [`GeoPos2`](crate::geometry::GeoPos2) for the same pair without an elevation,
//! which is what a map projection or a waypoint is. [`crate::graphics`] converts
//! between a local `Vector3` and a geographic `GeoPos3`.
//!

/// A 2-dimensional rectangle
#[derive(Debug, Copy, Clone, Hash, Eq, PartialEq)]
pub struct Rect<N> {
    /// The top coordinate
    top: N,
    /// The bottom coordinate
    bottom: N,
    /// The left coordinate
    left: N,
    /// The right coordinate
    right: N,
}

impl<N> Rect<N> {
    /// Creates a rectangle from left, top, right, and bottom coordinates
    pub fn from_left_top_right_bottom(left: N, top: N, right: N, bottom: N) -> Self {
        Rect {
            top,
            bottom,
            left,
            right,
        }
    }
    /// Creates a rectangle from a top left corner and a bottom right corner
    pub fn from_corners(top_left: Point<N>, bottom_right: Point<N>) -> Self {
        let (left, top) = top_left.into_xy();
        let (bottom, right) = bottom_right.into_xy();
        Rect {
            top,
            bottom,
            left,
            right,
        }
    }
    /// Consumes this rectangle and returns its left, top, bottom, and right coordinates
    pub fn into_left_top_bottom_right(self) -> (N, N, N, N) {
        (self.left, self.top, self.bottom, self.right)
    }

    pub fn set_top(&mut self, top: N) {
        self.top = top;
    }
    pub fn set_left(&mut self, left: N) {
        self.left = left;
    }
    pub fn set_bottom(&mut self, bottom: N) {
        self.bottom = bottom;
    }
    pub fn set_right(&mut self, right: N) {
        self.right = right;
    }

    /// Determines whether this rectangle contains a point
    ///
    /// For this calculation, the bottom and left edges are inside the rectangle, while the
    /// top and right edges are outside.
    pub fn contains(&self, point: Point<N>) -> bool
    where
        N: PartialOrd,
    {
        let (x, y) = point.into_xy();
        x >= self.left && x < self.right && y >= self.bottom && y < self.top
    }
}

impl<N: Clone> Rect<N> {
    pub fn top(&self) -> N {
        self.top.clone()
    }
    pub fn bottom(&self) -> N {
        self.bottom.clone()
    }
    pub fn left(&self) -> N {
        self.left.clone()
    }
    pub fn right(&self) -> N {
        self.right.clone()
    }
}

/// A 2D point
#[derive(Debug, Copy, Clone)]
pub struct Point<N> {
    /// The X coordinate
    x: N,
    /// The Y coordinate
    y: N,
}

impl<N> Point<N> {
    /// Creates a point from X and Y coordinates
    pub fn from_xy(x: N, y: N) -> Self {
        Point { x, y }
    }
    pub fn set_x(&mut self, x: N) {
        self.x = x;
    }
    pub fn set_y(&mut self, y: N) {
        self.y = y;
    }
    pub fn into_xy(self) -> (N, N) {
        (self.x, self.y)
    }
}

impl<N: Clone> Point<N> {
    pub fn x(&self) -> N {
        self.x.clone()
    }
    pub fn y(&self) -> N {
        self.y.clone()
    }
}

impl<N> From<(N, N)> for Point<N> {
    /// Converts an (x, y) pair into a point
    fn from((x, y): (N, N)) -> Self {
        Point::from_xy(x, y)
    }
}

/// A 2-dimensional size: a width and a height, with no position.
///
/// [`Point`] answers "where" and this answers "how big", and X-Plane's APIs are
/// consistent about the difference: a popup's bounds are a [`Rect`], while a cockpit
/// device's screen and bezel are specified as width and height with their position
/// given separately.
#[derive(Debug, Copy, Clone)]
pub struct Size<N> {
    /// The width
    width: N,
    /// The height
    height: N,
}

impl<N> Size<N> {
    /// Creates a size from a width and a height
    pub fn from_wh(width: N, height: N) -> Self {
        Size { width, height }
    }
    pub fn set_width(&mut self, width: N) {
        self.width = width;
    }
    pub fn set_height(&mut self, height: N) {
        self.height = height;
    }
    pub fn into_wh(self) -> (N, N) {
        (self.width, self.height)
    }
}

impl<N: Clone> Size<N> {
    pub fn width(&self) -> N {
        self.width.clone()
    }
    pub fn height(&self) -> N {
        self.height.clone()
    }
}

impl<N> From<(N, N)> for Size<N> {
    /// Converts a (width, height) pair into a size
    fn from((width, height): (N, N)) -> Self {
        Size::from_wh(width, height)
    }
}

/// A 3-dimensional vector: a position, offset, direction or velocity in 3-D.
///
/// Unlike [`Rect`] and [`Point`], which are 2-D window geometry in pixels, this
/// is a general-purpose carrier for the crate's 3-D APIs; the coordinate system
/// and units are whatever the API that accepts or returns it uses (X-Plane's
/// local, "OpenGL" coordinates are meters with +Y up, in a frame whose origin
/// moves as the aircraft flies). Consult the individual API - for instance
/// [`crate::scenery`] - for its convention.
///
/// The component type `T` carries the precision an SDK API asks for: the
/// simulator's float APIs give and take `Vector3<f32>` (a
/// [`crate::scenery::ProbeHit`], the sound module), while the coordinate
/// conversion in [`crate::graphics`] uses `Vector3<f64>`, because
/// `XPLMWorldToLocal` and `XPLMLocalToWorld` are declared with `double`. Going
/// from `f32` to `f64` is lossless and available through [`Into`]; the reverse
/// loses precision, so it is a `TryFrom` that says so at the call site.
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct Vector3<T> {
    /// The X component
    pub x: T,
    /// The Y component (up, in X-Plane's local coordinates)
    pub y: T,
    /// The Z component
    pub z: T,
}

impl<T> Vector3<T> {
    /// Creates a vector from its X, Y and Z components
    pub fn new(x: T, y: T, z: T) -> Self {
        Vector3 { x, y, z }
    }

    /// Consumes this vector and returns its X, Y and Z components
    pub fn into_tuple(self) -> (T, T, T) {
        (self.x, self.y, self.z)
    }
}

impl<T> From<(T, T, T)> for Vector3<T> {
    /// Converts an (x, y, z) triple into a vector
    fn from((x, y, z): (T, T, T)) -> Self {
        Vector3::new(x, y, z)
    }
}

/// Widens a single-precision vector to double precision. This is lossless,
/// which is why it is a `From` and not a `TryFrom`.
impl From<Vector3<f32>> for Vector3<f64> {
    fn from(value: Vector3<f32>) -> Self {
        Self {
            x: f64::from(value.x),
            y: f64::from(value.y),
            z: f64::from(value.z),
        }
    }
}

/// Which component of a [`Vector3`] a narrowing conversion rejected.
///
/// Produced by `TryFrom<Vector3<f64>> for Vector3<f32>`; only the first
/// offending component is reported.
#[derive(thiserror::Error, Debug, Copy, Clone, PartialEq, Eq)]
pub enum Vector3PrecisionError {
    /// The X component is not a finite number an `f32` can represent.
    #[error("x is not representable as an f32")]
    X,
    /// The Y component is not a finite number an `f32` can represent.
    #[error("y is not representable as an f32")]
    Y,
    /// The Z component is not a finite number an `f32` can represent.
    #[error("z is not representable as an f32")]
    Z,
}

/// Narrows a vector from `f64` to `f32` components.
///
/// This is fallible because `f64` holds values an `f32` cannot. A component is
/// rejected when it is not finite (`NaN` or one of the infinities) or when its
/// magnitude exceeds [`f32::MAX`]; anything inside that range converts, exact or
/// not.
impl TryFrom<Vector3<f64>> for Vector3<f32> {
    type Error = Vector3PrecisionError;

    fn try_from(value: Vector3<f64>) -> Result<Self, Self::Error> {
        let Vector3 { x, y, z } = value;
        Ok(Vector3 {
            x: narrow_to_f32(x).ok_or(Vector3PrecisionError::X)?,
            y: narrow_to_f32(y).ok_or(Vector3PrecisionError::Y)?,
            z: narrow_to_f32(z).ok_or(Vector3PrecisionError::Z)?,
        })
    }
}

/// Three rotations: heading (yaw), pitch and roll, in the order X-Plane applies
/// them.
///
/// X-Plane reports an object's orientation as exactly this triple everywhere one
/// is placed (`XPLMDrawInfo_t`, `XPLMInstanceObject_t`), so the crate carries it
/// as a single value rather than three fields that always travel together.
///
/// # Composition
///
/// The fields are listed in the order the rotations are applied, which is the
/// aerospace convention X-Plane uses:
///
/// 1. turn to the desired **heading**, about the frame's up axis;
/// 2. then **pitch** up or down, about the body's lateral axis, i.e. the lateral
///    axis as it already points after that turn;
/// 3. last **roll**, about the body's longitudinal axis.
///
/// Composition is not commutative, so this is the part to get right when turning
/// the triple into a quaternion or matrix: the same three numbers applied in
/// another order describe a different attitude.
///
/// The heading axis is called "up" without qualification because which axis that
/// names depends on the frame the orientation belongs to. In the local
/// OpenGL/tangent-plane coordinates this crate's poses use, it is the tangent
/// plane's own up axis, at an origin that moves as the aircraft flies; in the
/// geographic ("true") coordinates [`crate::graphics::local_to_world`] converts to
/// and from, it is the zenith at the aircraft's position. Those are not quite the
/// same direction, so a heading is only meaningful together with its frame.
///
/// Note that this is *not* the order the SDK's structs list the components in
/// (`pitch, heading, roll`): that listing says nothing about application order,
/// and X-Plane comments there only on each field's units and sign. Fields here are
/// named, so a conversion from a C pose assigns by name - what must never happen
/// is reading a C triple into these fields positionally.
///
/// As with [`GeoPos3`], the component type `T` decides what the units are: plain
/// floats mean **degrees**, which is what every X-Plane API uses. An `f32` triple
/// widens losslessly to the `f64` form, so the double-precision pose API is
/// reachable without giving up anything; the reverse is fallible, see the
/// [`TryFrom`] impl below.
///
/// The component types can also carry the units in the type system. With the
/// `uom_conv` feature enabled, `EulerAngles<Angle<SI<f64>, f64>>` (quantities from
/// the `uom` crate) is an orientation whose components are angles, and both
/// directions convert automatically; the plain form is always **degrees**, never
/// radians. Note that `uom` keeps an angle in its base unit internally, so
/// converting degrees out again is a round trip through radians and need not give
/// the bit-identical number that went in. The signatures, simplified:
///
/// ```ignore
/// impl<V> From<EulerAngles<V>> for EulerAngles<Angle<SI<V>, V>> { ... }
/// impl<V> From<EulerAngles<Angle<SI<V>, V>>> for EulerAngles<V> { ... }
/// ```
///
/// The signs are X-Plane's: `heading` increasing is clockwise, `pitch` positive is
/// nose up, `roll` positive is right wing down. The first two are stated by
/// `XPLMDrawInfo_t` and `XPLMInstanceObject_t`; X-Plane says nothing there about the
/// sign of `roll`, so that one is documented from the simulator's behavior.
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct EulerAngles<T> {
    /// Rotation about the frame's up axis (yaw); degrees when `T` is a plain float,
    /// increasing clockwise. Applied first
    pub heading: T,
    /// Rotation about the body's lateral axis; degrees when `T` is a plain float,
    /// positive is nose up. Applied second, through the heading
    pub pitch: T,
    /// Rotation about the body's longitudinal axis; degrees when `T` is a plain
    /// float, positive is right wing down. Applied last
    pub roll: T,
}

impl<T> EulerAngles<T> {
    /// Creates an `EulerAngles` from its heading, pitch and roll components, in
    /// that order - the order they are applied in
    pub fn new(heading: T, pitch: T, roll: T) -> Self {
        EulerAngles {
            heading,
            pitch,
            roll,
        }
    }

    /// Consumes this triple and returns its (heading, pitch, roll) components
    pub fn into_tuple(self) -> (T, T, T) {
        (self.heading, self.pitch, self.roll)
    }
}

impl<T> From<(T, T, T)> for EulerAngles<T> {
    /// Converts a (heading, pitch, roll) triple into rotations
    fn from((heading, pitch, roll): (T, T, T)) -> Self {
        EulerAngles::new(heading, pitch, roll)
    }
}

/// Widens single-precision rotations to double precision. This is lossless,
/// which is why it is a `From` and not a `TryFrom`: it is how an `f32` pose
/// becomes the double form that survives a local coordinate system shift.
impl From<EulerAngles<f32>> for EulerAngles<f64> {
    fn from(value: EulerAngles<f32>) -> Self {
        Self {
            heading: f64::from(value.heading),
            pitch: f64::from(value.pitch),
            roll: f64::from(value.roll),
        }
    }
}

/// Which component of an [`EulerAngles`] a narrowing conversion rejected.
///
/// Produced by `TryFrom<EulerAngles<f64>> for EulerAngles<f32>`; only the first
/// offending component is reported, in the order the rotations are applied.
#[derive(thiserror::Error, Debug, Copy, Clone, PartialEq, Eq)]
pub enum EulerAnglesPrecisionError {
    /// The heading is not a finite number an `f32` can represent.
    #[error("heading is not representable as an f32")]
    Heading,
    /// The pitch is not a finite number an `f32` can represent.
    #[error("pitch is not representable as an f32")]
    Pitch,
    /// The roll is not a finite number an `f32` can represent.
    #[error("roll is not representable as an f32")]
    Roll,
}

/// Narrows rotations from `f64` to `f32` components, for handing an orientation
/// to one of the single-precision APIs (`XPLMDrawInfo_t`,
/// `XPLMInstanceObject_t`).
///
/// This is fallible because `f64` holds values an `f32` cannot. A component is
/// rejected when it is not finite (`NaN` or one of the infinities) or when its
/// magnitude exceeds [`f32::MAX`]; anything inside that range converts, exact or
/// not.
///
/// As with the other narrowings, the check is about representability, not
/// plausibility: a heading of 540° narrows without complaint, because deciding
/// what counts as a sane angle stays the caller's business.
impl TryFrom<EulerAngles<f64>> for EulerAngles<f32> {
    type Error = EulerAnglesPrecisionError;

    fn try_from(value: EulerAngles<f64>) -> Result<Self, Self::Error> {
        let EulerAngles {
            heading,
            pitch,
            roll,
        } = value;
        Ok(EulerAngles {
            heading: narrow_to_f32(heading).ok_or(EulerAnglesPrecisionError::Heading)?,
            pitch: narrow_to_f32(pitch).ok_or(EulerAnglesPrecisionError::Pitch)?,
            roll: narrow_to_f32(roll).ok_or(EulerAnglesPrecisionError::Roll)?,
        })
    }
}

/// A geographic position on Earth: latitude, longitude and elevation.
///
/// This packages the latitude-longitude-elevation triple that recurs through
/// the SDK as one composite value for convenience. Unlike [`Vector3`], whose
/// three components share a type, lat/lon and elevation are different
/// quantities, so the type is generic over both: `GeoPos3<L, E>`.
///
/// # Units
///
/// The units follow whatever `L` and `E` are. X-Plane always speaks **decimal
/// degrees** for latitude and longitude and **meters MSL** (mean sea level) for
/// elevation, and that is what the `GeoPos3<f64, f64>` values
/// [`crate::graphics::local_to_world`] and
/// [`crate::graphics::world_to_local`] exchange means. `GeoPos3<f32, f32>` uses
/// the same units at `f32` precision: widening `f32` to `f64` is lossless (see
/// the [`From`] impl below), narrowing is the fallible direction, see the
/// [`TryFrom`] impl.
///
/// The component types can also carry the units in the type system. With the
/// `uom_conv` feature enabled, `GeoPos3<Angle<SI<f64>, f64>, Length<SI<f64>,
/// f64>>` (quantities from the `uom` crate) is a position whose lat/lon is an
/// angle and whose elevation is a length, and both directions convert
/// automatically. Note that `uom` keeps an angle in its base unit internally,
/// so converting degrees out again is a round trip through radians and need not
/// give the bit-identical number that went in. The signatures, simplified:
///
/// ```ignore
/// impl<V> From<GeoPos3<V, V>> for GeoPos3<Angle<SI<V>, V>, Length<SI<V>, V>> { ... }
/// impl<V> From<GeoPos3<Angle<SI<V>, V>, Length<SI<V>, V>>> for GeoPos3<V, V> { ... }
/// ```
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct GeoPos3<L, E> {
    /// The latitude, in decimal degrees when `L` is a plain float
    pub latitude: L,
    /// The longitude, in decimal degrees when `L` is a plain float
    pub longitude: L,
    /// The elevation, in meters MSL (mean sea level) when `E` is a plain float
    pub elevation: E,
}

impl<L, E> GeoPos3<L, E> {
    /// Creates a GeoPos3 from its lat, lon and elev components
    pub fn new(latitude: L, longitude: L, elevation: E) -> Self {
        Self {
            latitude,
            longitude,
            elevation,
        }
    }

    /// Consumes this position and returns its latitude, longitude and elevation
    /// components
    pub fn into_tuple(self) -> (L, L, E) {
        (self.latitude, self.longitude, self.elevation)
    }
}

impl<L, E> From<(L, L, E)> for GeoPos3<L, E> {
    /// Converts a (latitude, longitude, elevation) triple into a position
    fn from((latitude, longitude, elevation): (L, L, E)) -> Self {
        GeoPos3::new(latitude, longitude, elevation)
    }
}

/// Widens a single-precision geographic position to double precision. This is
/// lossless, which is why it is a `From` and not a `TryFrom`; the reverse
/// direction below is the fallible one.
impl From<GeoPos3<f32, f32>> for GeoPos3<f64, f64> {
    fn from(value: GeoPos3<f32, f32>) -> Self {
        Self {
            latitude: f64::from(value.latitude),
            longitude: f64::from(value.longitude),
            elevation: f64::from(value.elevation),
        }
    }
}

/// Which component of a [`GeoPos3`] a narrowing conversion rejected.
///
/// Produced by `TryFrom<GeoPos3<f64, f64>> for GeoPos3<f32, f32>`; only the
/// first offending component is reported.
#[derive(thiserror::Error, Debug, Copy, Clone, PartialEq, Eq)]
pub enum GeoPos3PrecisionError {
    /// The latitude is not a finite number an `f32` can represent.
    #[error("latitude is not representable as an f32")]
    Latitude,
    /// The longitude is not a finite number an `f32` can represent.
    #[error("longitude is not representable as an f32")]
    Longitude,
    /// The elevation is not a finite number an `f32` can represent.
    #[error("elevation is not representable as an f32")]
    Elevation,
}

/// Narrows a geographic position from `f64` to `f32` components.
///
/// This is fallible because `f64` holds values an `f32` cannot. A component is
/// rejected when it is not finite (`NaN` or one of the infinities) or when its
/// magnitude exceeds [`f32::MAX`]; anything inside that range converts, exact or
/// not.
///
/// The check is about representability, not geographic validity. Latitudes
/// beyond ±90° and longitudes beyond ±180° pass through unchanged, because
/// X-Plane's local coordinate system extrapolates outside the local patch (a
/// probe far from the aircraft converts back to odd angles legitimately), and
/// deciding what counts as a plausible coordinate belongs to the caller.
impl TryFrom<GeoPos3<f64, f64>> for GeoPos3<f32, f32> {
    type Error = GeoPos3PrecisionError;

    fn try_from(value: GeoPos3<f64, f64>) -> Result<Self, Self::Error> {
        let GeoPos3 {
            latitude,
            longitude,
            elevation,
        } = value;
        Ok(GeoPos3 {
            latitude: narrow_to_f32(latitude).ok_or(GeoPos3PrecisionError::Latitude)?,
            longitude: narrow_to_f32(longitude).ok_or(GeoPos3PrecisionError::Longitude)?,
            elevation: narrow_to_f32(elevation).ok_or(GeoPos3PrecisionError::Elevation)?,
        })
    }
}

/// The per-component check used by every narrowing conversion.
fn narrow_to_f32(value: f64) -> Option<f32> {
    if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
        return None;
    }
    Some(value as f32)
}

/// A place on the surface of the Earth: latitude and longitude, no elevation.
///
/// Several APIs require a position with no elevation attached, such as a map
/// projection, a waypoint, or a click turned back into a place. [`GeoPos3`]
/// always carries an elevation, so those APIs would have to invent one. This
/// type drops it.
///
/// # Units
///
/// If the type of `L` is `f32` or `f64`, the units are decimal degrees, which
/// is what X-Plane expects. Widening `f32` to `f64` is lossless, so it is a
/// [`From`]. Narrowing can lose the value, so it is a fallible [`TryFrom`].
///
/// With the `uom_conv` feature enabled, the pair converts to and from
/// `GeoPos2<Angle<SI<f64>, f64>>`, whose components are angle quantities. The
/// signatures, simplified:
///
/// ```ignore
/// impl<V> From<GeoPos2<V>> for GeoPos2<Angle<SI<V>, V>> { ... }
/// impl<V> From<GeoPos2<Angle<SI<V>, V>>> for GeoPos2<V> { ... }
/// ```
#[derive(Debug, Copy, Clone, Default, PartialEq)]
pub struct GeoPos2<L> {
    /// The latitude, in decimal degrees when `L` is a plain float
    pub latitude: L,
    /// The longitude, in decimal degrees when `L` is a plain float
    pub longitude: L,
}

impl<L> GeoPos2<L> {
    /// Creates a GeoPos2 from its lat and lon components
    pub fn new(latitude: L, longitude: L) -> Self {
        Self {
            latitude,
            longitude,
        }
    }

    /// Consumes this position and returns its latitude and longitude components
    pub fn into_tuple(self) -> (L, L) {
        (self.latitude, self.longitude)
    }
}

impl<L> From<(L, L)> for GeoPos2<L> {
    /// Converts a (latitude, longitude) pair into a position
    fn from((latitude, longitude): (L, L)) -> Self {
        GeoPos2::new(latitude, longitude)
    }
}

/// Widens a surface position from `f32` to `f64` components. The widening is
/// lossless, so it is a `From`. The reverse direction below is the fallible
/// one.
impl From<GeoPos2<f32>> for GeoPos2<f64> {
    fn from(value: GeoPos2<f32>) -> Self {
        Self {
            latitude: f64::from(value.latitude),
            longitude: f64::from(value.longitude),
        }
    }
}

/// Which component of a [`GeoPos2`] a narrowing conversion rejected.
///
/// Produced by `TryFrom<GeoPos2<f64>> for GeoPos2<f32>`; only the first
/// offending component is reported.
#[derive(thiserror::Error, Debug, Copy, Clone, PartialEq, Eq)]
pub enum GeoPos2PrecisionError {
    /// The latitude is not a finite number an `f32` can represent.
    #[error("latitude is not representable as an f32")]
    Latitude,
    /// The longitude is not a finite number an `f32` can represent.
    #[error("longitude is not representable as an f32")]
    Longitude,
}

/// Narrows a surface position from `f64` to `f32` components.
///
/// This is the rule [`GeoPos3`] uses: a component is rejected when it is not
/// finite or when its magnitude exceeds [`f32::MAX`]. It checks
/// representability, not geographic validity.
impl TryFrom<GeoPos2<f64>> for GeoPos2<f32> {
    type Error = GeoPos2PrecisionError;

    fn try_from(value: GeoPos2<f64>) -> Result<Self, Self::Error> {
        let GeoPos2 {
            latitude,
            longitude,
        } = value;
        Ok(GeoPos2 {
            latitude: narrow_to_f32(latitude).ok_or(GeoPos2PrecisionError::Latitude)?,
            longitude: narrow_to_f32(longitude).ok_or(GeoPos2PrecisionError::Longitude)?,
        })
    }
}
#[cfg(feature = "uom_conv")]
use uom::si::{
    angle::{degree, Angle},
    length::{meter, Length},
    Units, SI,
};

/// Interprets a plain `GeoPos3`'s degrees and meters as `uom` quantities
/// (degrees for lat/lon, meters for elevation). Requires `uom_conv`.
#[cfg(feature = "uom_conv")]
impl<V> From<GeoPos3<V, V>> for GeoPos3<Angle<SI<V>, V>, Length<SI<V>, V>>
where
    V: num::Num + uom::Conversion<V, T = V>,
    SI<V>: Units<V>,
    degree: uom::Conversion<V, T = V>,
    meter: uom::Conversion<V, T = V>,
{
    fn from(value: GeoPos3<V, V>) -> Self {
        Self {
            latitude: Angle::new::<degree>(value.latitude),
            longitude: Angle::new::<degree>(value.longitude),
            elevation: Length::new::<meter>(value.elevation),
        }
    }
}

/// Reduces a `uom`-typed `GeoPos3` back to raw degrees and meters. Requires
/// `uom_conv`.
#[cfg(feature = "uom_conv")]
impl<V> From<GeoPos3<Angle<SI<V>, V>, Length<SI<V>, V>>> for GeoPos3<V, V>
where
    V: num::Num + uom::Conversion<V, T = V>,
    SI<V>: Units<V>,
    degree: uom::Conversion<V, T = V>,
    meter: uom::Conversion<V, T = V>,
{
    fn from(value: GeoPos3<Angle<SI<V>, V>, Length<SI<V>, V>>) -> Self {
        Self {
            latitude: value.latitude.get::<degree>(),
            longitude: value.longitude.get::<degree>(),
            elevation: value.elevation.get::<meter>(),
        }
    }
}

/// Interprets a plain `GeoPos2`'s degrees as `uom` angle quantities. Requires
/// `uom_conv`.
#[cfg(feature = "uom_conv")]
impl<V> From<GeoPos2<V>> for GeoPos2<Angle<SI<V>, V>>
where
    V: num::Num + uom::Conversion<V, T = V>,
    SI<V>: Units<V>,
    degree: uom::Conversion<V, T = V>,
{
    fn from(value: GeoPos2<V>) -> Self {
        Self {
            latitude: Angle::new::<degree>(value.latitude),
            longitude: Angle::new::<degree>(value.longitude),
        }
    }
}

/// Reduces a `uom`-typed `GeoPos2` back to raw degrees. Requires `uom_conv`.
#[cfg(feature = "uom_conv")]
impl<V> From<GeoPos2<Angle<SI<V>, V>>> for GeoPos2<V>
where
    V: num::Num + uom::Conversion<V, T = V>,
    SI<V>: Units<V>,
    degree: uom::Conversion<V, T = V>,
{
    fn from(value: GeoPos2<Angle<SI<V>, V>>) -> Self {
        Self {
            latitude: value.latitude.get::<degree>(),
            longitude: value.longitude.get::<degree>(),
        }
    }
}

/// Interprets a plain `EulerAngles`' degrees as `uom` angle quantities. Requires
/// `uom_conv`.
#[cfg(feature = "uom_conv")]
impl<V> From<EulerAngles<V>> for EulerAngles<Angle<SI<V>, V>>
where
    V: num::Num + uom::Conversion<V, T = V>,
    SI<V>: Units<V>,
    degree: uom::Conversion<V, T = V>,
{
    fn from(value: EulerAngles<V>) -> Self {
        Self {
            heading: Angle::new::<degree>(value.heading),
            pitch: Angle::new::<degree>(value.pitch),
            roll: Angle::new::<degree>(value.roll),
        }
    }
}

/// Reduces a `uom`-typed `EulerAngles` back to raw degrees, which is what every
/// X-Plane pose wants. Requires `uom_conv`.
#[cfg(feature = "uom_conv")]
impl<V> From<EulerAngles<Angle<SI<V>, V>>> for EulerAngles<V>
where
    V: num::Num + uom::Conversion<V, T = V>,
    SI<V>: Units<V>,
    degree: uom::Conversion<V, T = V>,
{
    fn from(value: EulerAngles<Angle<SI<V>, V>>) -> Self {
        Self {
            heading: value.heading.get::<degree>(),
            pitch: value.pitch.get::<degree>(),
            roll: value.roll.get::<degree>(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A component type that implements none of the derives' bounds, proving
    /// that `Vector3`, `EulerAngles` and `GeoPos3` place no requirements on their
    /// generic arguments: nothing in any of them needs `Debug`, `Copy` or `Default`.
    #[derive(Debug)]
    struct Opaque(&'static str);

    #[test]
    fn vector3_new_and_default_map_the_components() {
        let v = Vector3::new(1.5f32, -2.5, 3.5);
        assert_eq!((v.x, v.y, v.z), (1.5, -2.5, 3.5));
        assert_eq!(Vector3::<f64>::default(), Vector3::new(0.0, 0.0, 0.0));
    }

    #[test]
    fn vector3_converts_with_tuples() {
        assert_eq!(Vector3::from((1i32, 2, 3)), Vector3::new(1, 2, 3));
        assert_eq!(
            Vector3::new(1.0f32, 2.0, 3.0).into_tuple(),
            (1.0f32, 2.0, 3.0)
        );
    }

    #[test]
    fn vector3_widens_f32_to_f64_without_losing_bits() {
        // 0.1 has no exact binary representation at either width: what a lossless
        // widening owes us is the *f32 value*, not the decimal literal it was
        // written as, so narrowing back has to land on that same f32.
        let narrow = Vector3::new(0.1f32, f32::MAX, -0.5);
        let wide: Vector3<f64> = narrow.into();
        assert_eq!(
            wide,
            Vector3::new(
                f64::from(narrow.x),
                f64::from(narrow.y),
                f64::from(narrow.z)
            )
        );
        assert_ne!(wide.x, 0.1f64);
        assert_eq!(Vector3::<f32>::try_from(wide).unwrap(), narrow);

        // Widening cannot restore precision the f32 already lost.
        let third = 1.0f32 / 3.0;
        assert_ne!(f64::from(third), 1.0f64 / 3.0);
    }

    #[test]
    fn vector3_narrowing_keeps_values_f32_cannot_hold_exactly() {
        // Losing precision is the point of narrowing, so it happens silently...
        let wide = Vector3::new(1.0f64 / 3.0, -122.309_998, f64::from(f32::MAX));
        let narrow = Vector3::<f32>::try_from(wide).expect("everything is in range");
        assert_eq!(
            narrow,
            Vector3::new(wide.x as f32, wide.y as f32, wide.z as f32)
        );
        // ...and the boundary itself passes, because f32::MAX is representable.
        assert_eq!(narrow.z, f32::MAX);
        assert_ne!(f64::from(narrow.x), wide.x);
    }

    #[test]
    fn vector3_narrowing_rejects_unrepresentable_components() {
        let out_of_range = f64::from(f32::MAX) * 2.0;
        let bad_values = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, out_of_range];

        for bad in bad_values {
            let x = Vector3::<f32>::try_from(Vector3::new(bad, 0.0, 0.0));
            assert_eq!(
                x.err(),
                Some(Vector3PrecisionError::X),
                "x {bad} should not narrow"
            );

            let y = Vector3::<f32>::try_from(Vector3::new(0.0, bad, 0.0));
            assert_eq!(
                y.err(),
                Some(Vector3PrecisionError::Y),
                "y {bad} should not narrow"
            );

            let z = Vector3::<f32>::try_from(Vector3::new(0.0, 0.0, bad));
            assert_eq!(
                z.err(),
                Some(Vector3PrecisionError::Z),
                "z {bad} should not narrow"
            );
        }
    }

    #[test]
    fn vector3_narrowing_reports_the_first_offending_component() {
        let wide = Vector3::new(0.0, f64::from(f32::MAX) * 2.0, f64::NAN);
        assert_eq!(
            Vector3::<f32>::try_from(wide).err(),
            Some(Vector3PrecisionError::Y)
        );
    }

    #[test]
    fn euler_angles_new_and_default_map_the_components() {
        // A distinct value per axis, given in composition order: heading 270°,
        // pitch +2.5°, roll -0.5°.
        let e = EulerAngles::new(270.0f32, 2.5, -0.5);
        assert_eq!((e.heading, e.pitch, e.roll), (270.0, 2.5, -0.5));
        assert_eq!(
            EulerAngles::<f64>::default(),
            EulerAngles::new(0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn euler_angles_narrow_f64_to_f32_keeping_what_f32_can_hold() {
        // Losing precision is the point of narrowing, so it happens silently...
        let wide = EulerAngles::new(1.0f64 / 3.0, -122.309_998, f64::from(f32::MAX));
        let narrow = EulerAngles::<f32>::try_from(wide).expect("everything is in range");
        assert_eq!(
            narrow,
            EulerAngles::new(wide.heading as f32, wide.pitch as f32, wide.roll as f32)
        );
        // ...the boundary itself passes, because f32::MAX is representable...
        assert_eq!(narrow.roll, f32::MAX);
        assert_ne!(f64::from(narrow.heading), wide.heading);

        // A value `f32` can hold exactly survives both widths untouched, which is
        // what makes the pair safe to bounce across the f32/f64 API boundary.
        let exact = EulerAngles::new(90.5f64, -1.25, 0.0);
        assert_eq!(
            EulerAngles::<f64>::from(EulerAngles::<f32>::try_from(exact).unwrap()),
            exact
        );
    }

    #[test]
    fn euler_angles_narrowing_rejects_unrepresentable_components() {
        let out_of_range = f64::from(f32::MAX) * 2.0;
        let bad_values = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, out_of_range];

        for bad in bad_values {
            let heading = EulerAngles::<f32>::try_from(EulerAngles::new(bad, 0.0, 0.0));
            assert_eq!(
                heading.err(),
                Some(EulerAnglesPrecisionError::Heading),
                "heading {bad} should not narrow"
            );

            let pitch = EulerAngles::<f32>::try_from(EulerAngles::new(0.0, bad, 0.0));
            assert_eq!(
                pitch.err(),
                Some(EulerAnglesPrecisionError::Pitch),
                "pitch {bad} should not narrow"
            );

            let roll = EulerAngles::<f32>::try_from(EulerAngles::new(0.0, 0.0, bad));
            assert_eq!(
                roll.err(),
                Some(EulerAnglesPrecisionError::Roll),
                "roll {bad} should not narrow"
            );
        }
    }

    #[test]
    fn euler_angles_narrowing_reports_the_first_offending_component() {
        // First in composition order, which is also the field order here.
        let wide = EulerAngles::new(0.0, f64::from(f32::MAX) * 2.0, f64::NAN);
        assert_eq!(
            EulerAngles::<f32>::try_from(wide).err(),
            Some(EulerAnglesPrecisionError::Pitch)
        );

        let wide = EulerAngles::new(f64::NAN, f64::from(f32::MAX) * 2.0, 0.0);
        assert_eq!(
            EulerAngles::<f32>::try_from(wide).err(),
            Some(EulerAnglesPrecisionError::Heading)
        );
    }

    #[test]
    fn euler_angles_widen_f32_to_f64_without_losing_bits() {
        // Same contract as the vector's: the f32 value survives exactly, which a
        // degree value read out of a `uom` angle or an f32 pose relies on.
        let narrow = EulerAngles::new(270.0f32, 0.1, -f32::MAX);
        let wide: EulerAngles<f64> = narrow.into();
        assert_eq!(
            wide,
            EulerAngles::new(
                f64::from(narrow.heading),
                f64::from(narrow.pitch),
                f64::from(narrow.roll)
            )
        );
        assert_ne!(wide.pitch, 0.1f64);
    }

    #[test]
    fn euler_angles_converts_with_tuples() {
        // The tuple order is the field order, i.e. the order the rotations compose
        // (heading, pitch, roll), so a tuple is never a way to slip a different
        // composition in behind the type's back.
        assert_eq!(
            EulerAngles::from((90.0f32, -1.5, 3.25)),
            EulerAngles::new(90.0, -1.5, 3.25)
        );
        assert_eq!(EulerAngles::new(1i16, 2, 3).into_tuple(), (1i16, 2, 3));
    }

    #[test]
    fn all_shared_types_accept_any_component_type() {
        let v = Vector3::new(Opaque("x"), Opaque("y"), Opaque("z"));
        let (x, _, _) = v.into_tuple();
        assert_eq!(x.0, "x");

        let p = GeoPos3::from((Opaque("lat"), Opaque("lon"), Opaque("elev")));
        let (_, _, elevation) = p.into_tuple();
        assert_eq!(elevation.0, "elev");

        let surface = GeoPos2::from((Opaque("lat"), Opaque("lon")));
        let (latitude, _) = surface.into_tuple();
        assert_eq!(latitude.0, "lat");

        let e = EulerAngles::from((Opaque("heading"), Opaque("pitch"), Opaque("roll")));
        assert_eq!(
            (e.heading.0, e.pitch.0, e.roll.0),
            ("heading", "pitch", "roll")
        );
    }

    #[test]
    fn widening_is_lossless_for_every_shared_type() {
        // One place to see that the shared types agree on what `From` means:
        // widening never fails and never changes the value.
        let v: Vector3<f64> = Vector3::new(0.5f32, -0.25, f32::MAX).into();
        let e: EulerAngles<f64> = EulerAngles::new(0.5f32, -0.25, f32::MAX).into();
        let p: GeoPos3<f64, f64> = GeoPos3::new(0.5f32, -0.25, f32::MAX).into();
        let surface: GeoPos2<f64> = GeoPos2::new(0.5f32, -0.25).into();
        assert_eq!(v.into_tuple(), (0.5f64, -0.25, f64::from(f32::MAX)));
        assert_eq!(e.into_tuple(), (0.5f64, -0.25, f64::from(f32::MAX)));
        assert_eq!(p.into_tuple(), (0.5f64, -0.25, f64::from(f32::MAX)));
        assert_eq!(surface.into_tuple(), (0.5f64, -0.25));
    }

    #[test]
    fn geopos3_new_and_default_map_the_components() {
        let p = GeoPos3::new(47.45, -122.31, 12.5);
        assert_eq!(
            (p.latitude, p.longitude, p.elevation),
            (47.45, -122.31, 12.5)
        );
        assert_eq!(GeoPos3::<f64, f64>::default(), GeoPos3::new(0.0, 0.0, 0.0));
    }

    #[test]
    fn geopos3_widens_f32_to_f64_without_losing_bits() {
        let narrow = GeoPos3::new(47.45f32, -122.31, f32::MAX);
        let wide: GeoPos3<f64, f64> = narrow.into();
        assert_eq!(
            wide,
            GeoPos3::new(
                f64::from(narrow.latitude),
                f64::from(narrow.longitude),
                f64::from(narrow.elevation)
            )
        );
        // And the fallible direction takes it back, because widening never
        // produces something f32 cannot hold.
        assert_eq!(GeoPos3::<f32, f32>::try_from(wide).unwrap(), narrow);
    }

    #[test]
    fn geopos3_converts_with_tuples() {
        assert_eq!(
            GeoPos3::from((1.0f64, 2.0, 3.0)),
            GeoPos3::new(1.0f64, 2.0, 3.0)
        );
        // Latitude/longitude and elevation are independent generic arguments, so
        // a position need not use one type for all three components.
        assert_eq!(GeoPos3::new(1i8, 2, 3u32).into_tuple(), (1i8, 2, 3u32));
    }

    #[test]
    fn geopos3_narrows_representable_components() {
        let wide = GeoPos3::new(47.450_001_f64, -122.309_998, f64::from(f32::MAX));
        let narrow = GeoPos3::<f32, f32>::try_from(wide).expect("everything is in range");
        assert_eq!(
            narrow,
            GeoPos3::new(
                wide.latitude as f32,
                wide.longitude as f32,
                wide.elevation as f32
            )
        );
        // The boundary itself passes: f32::MAX is exactly representable...
        assert_eq!(narrow.elevation, f32::MAX);
        // ...and a value too precise for f32 narrows instead of failing, because
        // losing precision is not losing the coordinate.
        assert_ne!(f64::from(narrow.latitude), wide.latitude);
    }

    #[test]
    fn geopos3_narrowing_rejects_unrepresentable_components() {
        let out_of_range = f64::from(f32::MAX) * 2.0;
        let bad_values = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, out_of_range];

        for bad in bad_values {
            let latitude = GeoPos3::<f32, f32>::try_from(GeoPos3::new(bad, 0.0, 0.0));
            assert_eq!(
                latitude.err(),
                Some(GeoPos3PrecisionError::Latitude),
                "latitude {bad} should not narrow"
            );

            let longitude = GeoPos3::<f32, f32>::try_from(GeoPos3::new(0.0, bad, 0.0));
            assert_eq!(
                longitude.err(),
                Some(GeoPos3PrecisionError::Longitude),
                "longitude {bad} should not narrow"
            );

            let elevation = GeoPos3::<f32, f32>::try_from(GeoPos3::new(0.0, 0.0, bad));
            assert_eq!(
                elevation.err(),
                Some(GeoPos3PrecisionError::Elevation),
                "elevation {bad} should not narrow"
            );
        }
    }

    #[test]
    fn geopos3_narrowing_reports_the_first_offending_component() {
        let wide = GeoPos3::new(0.0, 47.45, f64::NAN);
        assert_eq!(
            GeoPos3::<f32, f32>::try_from(wide).err(),
            Some(GeoPos3PrecisionError::Elevation)
        );
    }

    #[test]
    fn geopos3_narrowing_allows_underflow_to_zero() {
        // A coordinate smaller than an f32 subnormal collapses to 0.0. That is
        // precision loss, so the conversion does it silently rather than failing.
        let tiny = GeoPos3::new(1e-60, 0.0, 0.0);
        assert_eq!(
            GeoPos3::<f32, f32>::try_from(tiny).unwrap(),
            GeoPos3::new(0.0f32, 0.0, 0.0)
        );
    }

    #[test]
    fn geopos2_new_and_default_map_the_components() {
        let p = GeoPos2::new(47.45, -122.31);
        assert_eq!((p.latitude, p.longitude), (47.45, -122.31));
        assert_eq!(GeoPos2::<f64>::default(), GeoPos2::new(0.0, 0.0));
    }

    #[test]
    fn geopos2_converts_with_tuples() {
        assert_eq!(GeoPos2::from((1.0f64, 2.0)), GeoPos2::new(1.0f64, 2.0));
        // The component type is generic, so a position need not be a pair of
        // floats at all. One parameter rather than `GeoPos3`'s two: latitude and
        // longitude are the same quantity, so they are always the same type.
        assert_eq!(GeoPos2::new(1i8, 2).into_tuple(), (1i8, 2i8));
    }

    #[test]
    fn geopos2_widens_f32_to_f64_without_losing_bits() {
        let narrow = GeoPos2::new(47.45f32, -122.31);
        let wide: GeoPos2<f64> = narrow.into();
        assert_eq!(
            wide,
            GeoPos2::new(f64::from(narrow.latitude), f64::from(narrow.longitude))
        );
        // And the fallible direction takes it back, because widening never
        // produces something f32 cannot hold.
        assert_eq!(GeoPos2::<f32>::try_from(wide).unwrap(), narrow);
    }

    #[test]
    fn geopos2_narrows_representable_components() {
        let wide = GeoPos2::new(47.450_001_f64, f64::from(f32::MAX));
        let narrow = GeoPos2::<f32>::try_from(wide).expect("everything is in range");
        assert_eq!(
            narrow,
            GeoPos2::new(wide.latitude as f32, wide.longitude as f32)
        );
        // The boundary itself passes: f32::MAX is exactly representable...
        assert_eq!(narrow.longitude, f32::MAX);
        // ...and a value too precise for f32 narrows instead of failing, because
        // losing precision is not losing the place.
        assert_ne!(f64::from(narrow.latitude), wide.latitude);
    }

    #[test]
    fn geopos2_narrowing_rejects_unrepresentable_components() {
        let out_of_range = f64::from(f32::MAX) * 2.0;
        let bad_values = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, out_of_range];

        for bad in bad_values {
            let latitude = GeoPos2::<f32>::try_from(GeoPos2::new(bad, 0.0));
            assert_eq!(
                latitude.err(),
                Some(GeoPos2PrecisionError::Latitude),
                "latitude {bad} should not narrow"
            );

            let longitude = GeoPos2::<f32>::try_from(GeoPos2::new(0.0, bad));
            assert_eq!(
                longitude.err(),
                Some(GeoPos2PrecisionError::Longitude),
                "longitude {bad} should not narrow"
            );
        }
    }

    #[test]
    fn geopos2_narrowing_reports_the_first_offending_component() {
        let wide = GeoPos2::new(47.45, f64::NAN);
        assert_eq!(
            GeoPos2::<f32>::try_from(wide).err(),
            Some(GeoPos2PrecisionError::Longitude)
        );
    }

    #[test]
    fn geopos2_narrowing_allows_underflow_to_zero() {
        // A coordinate smaller than an f32 subnormal collapses to 0.0. That is
        // precision loss, so the conversion does it silently rather than failing.
        let tiny = GeoPos2::new(1e-60, 0.0);
        assert_eq!(
            GeoPos2::<f32>::try_from(tiny).unwrap(),
            GeoPos2::new(0.0f32, 0.0)
        );
    }

    #[test]
    fn a_geopos3_without_its_elevation_is_a_geopos2() {
        // The two types describe the same place, and the pair is what the map
        // queries trade in, so the projection from triple to pair has to agree
        // with what went in.
        let p = GeoPos3::new(46.503, 15.9232, 441.0);
        let surface = GeoPos2::new(p.latitude, p.longitude);
        assert_eq!((surface.latitude, surface.longitude), (46.503, 15.9232));
    }

    #[cfg(feature = "uom_conv")]
    mod uom_conversions {
        use super::*;
        use uom::si::{
            angle::{gon, radian},
            length::foot,
        };

        type Typed64 = GeoPos3<Angle<SI<f64>, f64>, Length<SI<f64>, f64>>;

        /// uom stores a quantity in its base unit, so an `Angle` built from
        /// degrees holds radians internally and reading degrees back goes through
        /// two more multiplications. That makes an f64 degree round trip
        /// *approximate*, and asserting exact equality here would document a
        /// guarantee the conversion does not give (and that users converting
        /// `GeoPos3` values should not rely on either).
        fn assert_close(actual: f64, expected: f64) {
            let tolerance = (expected.abs() * 1e-12).max(1e-12);
            assert!(
                (actual - expected).abs() <= tolerance,
                "{actual} is not close to {expected}"
            );
        }

        fn assert_close_f32(actual: f32, expected: f32) {
            let tolerance = (expected.abs() * 1e-6).max(1e-6);
            assert!(
                (actual - expected).abs() <= tolerance,
                "{actual} is not close to {expected}"
            );
        }

        #[test]
        fn plain_to_typed_and_back_preserves_the_values() {
            let plain = GeoPos3::new(47.45_f64, -122.31, 1_234.5);
            let typed: Typed64 = plain.into();
            let back = GeoPos3::<f64, f64>::from(typed);

            assert_close(back.latitude, plain.latitude);
            assert_close(back.longitude, plain.longitude);
            // Meter is uom's base length unit, so elevation survives exactly.
            assert_eq!(back.elevation, plain.elevation);
        }

        #[test]
        fn components_are_interpreted_as_degrees_and_meters() {
            // This is the test that catches a degrees-vs-radians (or meters-
            // vs-something) slip in the conversion, which no type error reports.
            let plain = GeoPos3::new(90.0_f64, -180.0, 1_000.0);
            let typed: Typed64 = plain.into();

            assert_close(typed.latitude.get::<radian>(), std::f64::consts::FRAC_PI_2);
            assert_close(typed.longitude.get::<degree>(), -180.0);
            assert_eq!(typed.elevation.get::<meter>(), 1_000.0);

            // ...and they really are quantities: asking for another unit returns a
            // converted number, not the raw one that went in.
            assert_close(typed.elevation.get::<foot>(), 3_280.839_895_013_123);
        }

        #[test]
        fn euler_angles_are_read_out_as_degrees() {
            // Quantities in, plain degrees out - the direction a pose needs. Each
            // component arrives in a *different* unit, so this pins both things a
            // type error cannot report: that degrees are what comes out (not the
            // radians uom keeps internally), and that a component stays in its own
            // field, where all three fields have the same type.
            let typed = EulerAngles {
                heading: Angle::new::<degree>(90.0_f64),
                pitch: Angle::new::<radian>(std::f64::consts::FRAC_PI_4),
                roll: Angle::new::<gon>(50.0_f64),
            };

            let plain = EulerAngles::<f64>::from(typed);
            assert_close(plain.heading, 90.0);
            assert_close(plain.pitch, 45.0);
            assert_close(plain.roll, 45.0);
        }

        #[test]
        fn plain_euler_angles_become_angle_quantities() {
            let typed: EulerAngles<Angle<SI<f64>, f64>> =
                EulerAngles::new(90.0_f64, -1.5, 45.0).into();

            assert_close(typed.heading.get::<radian>(), std::f64::consts::FRAC_PI_2);
            assert_close(typed.pitch.get::<degree>(), -1.5);
            // And they really are quantities: another unit converts the number
            // (400 gon per turn, so 45° is 50 gon).
            assert_close(typed.roll.get::<gon>(), 50.0);
        }

        #[test]
        fn euler_angles_round_trip_preserves_the_values() {
            let plain = EulerAngles::new(137.5_f64, -12.25, 45.0);
            let typed: EulerAngles<Angle<SI<f64>, f64>> = plain.into();
            let back = EulerAngles::<f64>::from(typed);

            // Approximate by necessity, for the reason `assert_close` documents.
            assert_close(back.heading, plain.heading);
            assert_close(back.pitch, plain.pitch);
            assert_close(back.roll, plain.roll);
        }

        #[test]
        fn the_impls_also_cover_f32_components() {
            let plain = GeoPos3::new(12.5_f32, -30.25, 100.0);
            let typed: GeoPos3<Angle<SI<f32>, f32>, Length<SI<f32>, f32>> = plain.into();
            assert_eq!(typed.elevation.get::<meter>(), 100.0f32);

            let back = GeoPos3::<f32, f32>::from(typed);
            assert_close_f32(back.latitude, plain.latitude);
            assert_close_f32(back.longitude, plain.longitude);
            assert_eq!(back.elevation, plain.elevation);
        }

        #[test]
        fn a_surface_position_round_trips_as_degrees() {
            let plain = GeoPos2::new(47.45_f64, -122.31);
            let typed: GeoPos2<Angle<SI<f64>, f64>> = plain.into();
            let back = GeoPos2::<f64>::from(typed);

            // Approximate by necessity, for the reason `assert_close` documents.
            assert_close(back.latitude, plain.latitude);
            assert_close(back.longitude, plain.longitude);
        }

        #[test]
        fn a_surface_position_is_a_pair_of_angle_quantities() {
            // The test that catches a degrees-vs-radians slip, which no type
            // error reports, and that a component stays in its own field, where
            // both fields have the same type.
            let typed: GeoPos2<Angle<SI<f64>, f64>> = GeoPos2::new(90.0_f64, -180.0).into();

            assert_close(typed.latitude.get::<radian>(), std::f64::consts::FRAC_PI_2);
            assert_close(typed.longitude.get::<degree>(), -180.0);

            // ...and it really is quantities: asking for another unit returns a
            // converted number, not the raw one that went in.
            assert_close(typed.latitude.get::<gon>(), 100.0);
        }

        #[test]
        fn typed_surface_positions_come_back_as_plain_degrees() {
            // The direction a plugin needs when a value arrives already typed:
            // each component goes in through a different unit, and degrees come
            // out of both.
            let typed = GeoPos2 {
                latitude: Angle::new::<radian>(-std::f64::consts::FRAC_PI_2),
                longitude: Angle::new::<gon>(150.0_f64),
            };

            let plain = GeoPos2::<f64>::from(typed);
            assert_close(plain.latitude, -90.0);
            assert_close(plain.longitude, 135.0);
        }

        #[test]
        fn the_surface_position_impls_also_cover_f32_components() {
            let plain = GeoPos2::new(12.5_f32, -30.25);
            let typed: GeoPos2<Angle<SI<f32>, f32>> = plain.into();
            let back = GeoPos2::<f32>::from(typed);

            assert_close_f32(back.latitude, plain.latitude);
            assert_close_f32(back.longitude, plain.longitude);
        }

        #[test]
        fn the_euler_angle_impls_also_cover_f32_components() {
            let plain = EulerAngles::new(12.5_f32, -30.25, 180.0);
            let typed: EulerAngles<Angle<SI<f32>, f32>> = plain.into();
            let back = EulerAngles::<f32>::from(typed);

            assert_close_f32(back.heading, plain.heading);
            assert_close_f32(back.pitch, plain.pitch);
            assert_close_f32(back.roll, plain.roll);
        }
    }
}
