//!
//! User interface geometry and 3-D/geographic coordinates
//!
//! The 2D coordinate system in X-Plane has its origin in the lower left corner of the window.
//! Its units are pixels. [More information about X-Plane's coordinate systems is available
//! here](http://www.xsquawkbox.net/xpsdk/mediawiki/ScreenCoordinates).
//!
//! The crate's 3-D APIs use the two types at the bottom of this module:
//! [`Vector3`](crate::geometry::Vector3) for a position, offset or direction in
//! whatever local frame an API defines, and
//! [`GeoPos3`](crate::geometry::GeoPos3) for a latitude/longitude/elevation
//! triple. [`crate::graphics`] converts between the two.
//!

/// A 2-dimensional rectangle
#[derive(Debug, Copy, Clone)]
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
/// the same units at `f32` precision; narrowing between the two is fallible,
/// see the [`TryFrom`] impl below.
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

/// The per-component check used by both narrowing conversions.
fn narrow_to_f32(value: f64) -> Option<f32> {
    if !value.is_finite() || value.abs() > f64::from(f32::MAX) {
        return None;
    }
    Some(value as f32)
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A component type that implements none of the derives' bounds, proving
    /// that `Vector3` and `GeoPos3` place no requirements on their generic
    /// arguments: nothing in either type needs `Debug`, `Copy` or `Default`.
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
    fn both_types_accept_any_component_type() {
        let v = Vector3::new(Opaque("x"), Opaque("y"), Opaque("z"));
        let (x, _, _) = v.into_tuple();
        assert_eq!(x.0, "x");

        let p = GeoPos3::from((Opaque("lat"), Opaque("lon"), Opaque("elev")));
        let (_, _, elevation) = p.into_tuple();
        assert_eq!(elevation.0, "elev");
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

    #[cfg(feature = "uom_conv")]
    mod uom_conversions {
        use super::*;
        use uom::si::{angle::radian, length::foot};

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
        fn the_impls_also_cover_f32_components() {
            let plain = GeoPos3::new(12.5_f32, -30.25, 100.0);
            let typed: GeoPos3<Angle<SI<f32>, f32>, Length<SI<f32>, f32>> = plain.into();
            assert_eq!(typed.elevation.get::<meter>(), 100.0f32);

            let back = GeoPos3::<f32, f32>::from(typed);
            assert_close_f32(back.latitude, plain.latitude);
            assert_close_f32(back.longitude, plain.longitude);
            assert_eq!(back.elevation, plain.elevation);
        }
    }
}
