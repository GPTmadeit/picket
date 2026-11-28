//! Geodesy on a sphere: ranges, bearings, dead reckoning, and the scope's projection.

use std::f64::consts::PI;

pub const EARTH_RADIUS_NM: f64 = 3440.065;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LatLon {
    pub lat: f64,
    pub lon: f64,
}

impl LatLon {
    pub const fn new(lat: f64, lon: f64) -> Self {
        Self { lat, lon }
    }

    pub fn is_valid(&self) -> bool {
        self.lat.is_finite() && self.lon.is_finite() && self.lat.abs() <= 90.0 && self.lon.abs() <= 180.0
    }
}

pub fn norm_deg(a: f64) -> f64 {
    let r = a.rem_euclid(360.0);
    if r >= 360.0 { 0.0 } else { r }
}

pub fn normalize_lon(lon: f64) -> f64 {
    let l = (lon + 180.0).rem_euclid(360.0) - 180.0;
    if l < -180.0 { l + 360.0 } else { l }
}

/// Smallest signed difference a - b in degrees, in (-180, 180].
pub fn angle_diff(a: f64, b: f64) -> f64 {
    let d = norm_deg(a - b);
    if d > 180.0 { d - 360.0 } else { d }
}

/// Great-circle range (NM) and initial true bearing (degrees) from `a` to `b`.
pub fn range_bearing(a: LatLon, b: LatLon) -> (f64, f64) {
    let (p1, p2) = (a.lat.to_radians(), b.lat.to_radians());
    let dl = (b.lon - a.lon).to_radians();
    let h = ((p2 - p1) / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    let d = 2.0 * h.sqrt().min(1.0).asin() * EARTH_RADIUS_NM;
    let y = dl.sin() * p2.cos();
    let x = p1.cos() * p2.sin() - p1.sin() * p2.cos() * dl.cos();
    (d, norm_deg(y.atan2(x).to_degrees()))
}

/// The point `dist_nm` from `a` along true bearing `bearing_deg`.
pub fn destination(a: LatLon, bearing_deg: f64, dist_nm: f64) -> LatLon {
    let d = dist_nm / EARTH_RADIUS_NM;
    let b = bearing_deg.to_radians();
    let p1 = a.lat.to_radians();
    let p2 = (p1.sin() * d.cos() + p1.cos() * d.sin() * b.cos()).clamp(-1.0, 1.0).asin();
    let l2 = a.lon.to_radians() + (b.sin() * d.sin() * p1.cos()).atan2(d.cos() - p1.sin() * p2.sin());
    LatLon::new(p2.to_degrees(), normalize_lon(l2.to_degrees()))
}

/// Azimuthal equidistant projection. Range and bearing from the centre are true, which is what
/// a radar scope shows. Coordinates are (east, north) in nautical miles.
#[derive(Clone, Copy, Debug)]
pub struct Projection {
    pub center: LatLon,
    sin_lat0: f64,
    cos_lat0: f64,
    lon0: f64,
}

impl Projection {
    pub fn new(center: LatLon) -> Self {
        let (s, c) = center.lat.to_radians().sin_cos();
        Self { center, sin_lat0: s, cos_lat0: c, lon0: center.lon.to_radians() }
    }

    /// None for points so far round the globe that the projection blows up.
    pub fn forward(&self, lat_deg: f64, lon_deg: f64) -> Option<(f64, f64)> {
        let (sp, cp) = lat_deg.to_radians().sin_cos();
        let (sdl, cdl) = (lon_deg.to_radians() - self.lon0).sin_cos();
        let east = cp * sdl;
        let north = self.cos_lat0 * sp - self.sin_lat0 * cp * cdl;
        let cos_c = self.sin_lat0 * sp + self.cos_lat0 * cp * cdl;
        let sin_c = (east * east + north * north).sqrt();
        let c = sin_c.atan2(cos_c);
        if c > 2.9 {
            return None;
        }
        let k = if sin_c < 1e-12 { 1.0 } else { c / sin_c };
        Some((east * k * EARTH_RADIUS_NM, north * k * EARTH_RADIUS_NM))
    }

    pub fn inverse(&self, east_nm: f64, north_nm: f64) -> LatLon {
        let rho = east_nm.hypot(north_nm);
        if rho < 1e-9 {
            return self.center;
        }
        let c = (rho / EARTH_RADIUS_NM).min(PI);
        let (sc, cc) = c.sin_cos();
        let lat = (cc * self.sin_lat0 + north_nm * sc * self.cos_lat0 / rho).clamp(-1.0, 1.0).asin();
        let lon = self.lon0 + (east_nm * sc).atan2(rho * self.cos_lat0 * cc - north_nm * self.sin_lat0 * sc);
        LatLon::new(lat.to_degrees(), normalize_lon(lon.to_degrees()))
    }
}

/// Where the sun is overhead at Unix time `t` (a low-precision almanac, good to about 0.1°).
pub fn subsolar(t: f64) -> LatLon {
    let d = t / 86400.0 - 10957.5; // days since J2000
    let g = (357.529 + 0.985_600_28 * d).to_radians();
    let q = 280.459 + 0.985_647_36 * d;
    let l = (q + 1.915 * g.sin() + 0.020 * (2.0 * g).sin()).to_radians();
    let e = (23.439 - 0.000_000_36 * d).to_radians();
    let dec = (e.sin() * l.sin()).asin();
    let ra = (e.cos() * l.sin()).atan2(l.cos()).to_degrees();
    let gmst = (18.697_374_558 + 24.065_709_824_419_08 * d).rem_euclid(24.0) * 15.0;
    LatLon::new(dec.to_degrees(), normalize_lon(ra - gmst))
}

/// Sine of the sun's elevation seen from `p`.
pub fn sun_sin_elev(p: LatLon, sun: LatLon) -> f64 {
    let (sa, ca) = p.lat.to_radians().sin_cos();
    let (sb, cb) = sun.lat.to_radians().sin_cos();
    sa * sb + ca * cb * (p.lon - sun.lon).to_radians().cos()
}

/// A latitude/longitude box holding every point within some range of a centre.
#[derive(Clone, Copy, Debug)]
pub struct GeoBox {
    pub min_lat: f64,
    pub max_lat: f64,
    pub min_lon: f64,
    pub max_lon: f64,
    pub all_lons: bool,
}

impl GeoBox {
    pub fn around(c: LatLon, radius_nm: f64) -> Self {
        let d = (radius_nm / EARTH_RADIUS_NM).min(PI);
        let dlat = d.to_degrees();
        let (min_lat, max_lat) = ((c.lat - dlat).max(-90.0), (c.lat + dlat).min(90.0));
        let s = d.sin() / c.lat.to_radians().cos().max(1e-9);
        if c.lat + dlat >= 90.0 || c.lat - dlat <= -90.0 || d >= PI / 2.0 || s >= 1.0 {
            return Self { min_lat, max_lat, min_lon: -180.0, max_lon: 180.0, all_lons: true };
        }
        let dlon = s.asin().to_degrees();
        Self { min_lat, max_lat, min_lon: c.lon - dlon, max_lon: c.lon + dlon, all_lons: false }
    }

    pub fn intersects(&self, min_lat: f64, max_lat: f64, min_lon: f64, max_lon: f64) -> bool {
        if max_lat < self.min_lat || min_lat > self.max_lat {
            return false;
        }
        if self.all_lons {
            return true;
        }
        [-360.0, 0.0, 360.0].iter().any(|s| max_lon + s >= self.min_lon && min_lon + s <= self.max_lon)
    }
}

/// 39°44.35'N 104°59.42'W
pub fn fmt_dm(p: LatLon) -> String {
    fn part(v: f64, pos: char, neg: char, width: usize) -> String {
        let h = if v < 0.0 { neg } else { pos };
        let a = v.abs();
        let mut deg = a.trunc();
        let mut min = ((a - deg) * 60.0 * 100.0).round() / 100.0;
        if min >= 60.0 {
            deg += 1.0;
            min = 0.0;
        }
        format!("{:0width$}°{:05.2}'{h}", deg as u32, min, width = width)
    }
    format!("{} {}", part(p.lat, 'N', 'S', 2), part(p.lon, 'E', 'W', 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sun_is_where_the_almanac_says() {
        // 2024-06-20 20:51 UTC, the June solstice: overhead near 23.44°N.
        let s = subsolar(1_718_916_660.0);
        assert!((s.lat - 23.44).abs() < 0.1, "{s:?}");
        // 2024-03-20 12:00 UTC, near the equinox: near the equator and the Greenwich meridian.
        let s = subsolar(1_710_936_000.0);
        assert!(s.lat.abs() < 0.5 && s.lon.abs() < 3.0, "{s:?}");
        assert!(sun_sin_elev(s, s) > 0.999);
    }

    fn close(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn range_and_bearing_along_the_cardinals() {
        let o = LatLon::new(0.0, 0.0);
        let (d, b) = range_bearing(o, LatLon::new(1.0, 0.0));
        assert!(close(d, 60.04, 0.05), "a degree of latitude is about 60 NM, got {d}");
        assert!(close(b, 0.0, 1e-9));
        let (_, b) = range_bearing(o, LatLon::new(0.0, 1.0));
        assert!(close(b, 90.0, 1e-9));
        let (_, b) = range_bearing(o, LatLon::new(-1.0, 0.0));
        assert!(close(b, 180.0, 1e-9));
        let (_, b) = range_bearing(o, LatLon::new(0.0, -1.0));
        assert!(close(b, 270.0, 1e-9));
    }

    #[test]
    fn destination_inverts_range_bearing() {
        let a = LatLon::new(39.7392, -104.9903);
        for brg in [0.0, 37.0, 90.0, 181.0, 300.0] {
            for dist in [0.5, 12.0, 250.0, 2500.0] {
                let b = destination(a, brg, dist);
                let (d2, b2) = range_bearing(a, b);
                assert!(close(d2, dist, 1e-6 * dist.max(1.0)), "{brg} {dist}: {d2}");
                assert!(angle_diff(b2, brg).abs() < 1e-6, "{brg} {dist}: {b2}");
            }
        }
    }

    #[test]
    fn projection_keeps_range_and_bearing_true() {
        let c = LatLon::new(51.5, -0.1);
        let p = Projection::new(c);
        for (brg, dist) in [(0.0, 10.0), (45.0, 100.0), (200.0, 900.0), (315.0, 3000.0)] {
            let q = destination(c, brg, dist);
            let (e, n) = p.forward(q.lat, q.lon).unwrap();
            assert!(close(e.hypot(n), dist, 1e-6 * dist), "range {dist}");
            assert!(angle_diff(norm_deg(e.atan2(n).to_degrees()), brg).abs() < 1e-6);
            let back = p.inverse(e, n);
            assert!(close(back.lat, q.lat, 1e-9) && close(back.lon, q.lon, 1e-9));
        }
        assert_eq!(p.forward(c.lat, c.lon), Some((0.0, 0.0)));
    }

    #[test]
    fn projection_across_the_antimeridian() {
        let p = Projection::new(LatLon::new(52.0, 179.5));
        let (e, _) = p.forward(52.0, -179.5).unwrap();
        assert!(e > 30.0 && e < 45.0, "one degree east across the dateline, got {e}");
    }

    #[test]
    fn bounding_box_holds_the_circle() {
        let c = LatLon::new(60.0, 10.0);
        let bx = GeoBox::around(c, 300.0);
        for brg in (0..360).step_by(5) {
            let q = destination(c, brg as f64, 299.0);
            assert!(bx.intersects(q.lat, q.lat, q.lon, q.lon), "bearing {brg}");
        }
        assert!(!bx.intersects(0.0, 1.0, 10.0, 11.0));
        let near_pole = GeoBox::around(LatLon::new(85.0, 0.0), 400.0);
        assert!(near_pole.all_lons);
        let dateline = GeoBox::around(LatLon::new(50.0, 179.0), 120.0);
        assert!(dateline.intersects(49.0, 51.0, -179.9, -179.0), "wraps across 180");
    }

    #[test]
    fn degrees_minutes_format() {
        assert_eq!(fmt_dm(LatLon::new(39.7392, -104.9903)), "39°44.35'N 104°59.42'W");
        assert_eq!(fmt_dm(LatLon::new(-0.5, 0.25)), "00°30.00'S 000°15.00'E");
        assert_eq!(fmt_dm(LatLon::new(10.99999999, 1.0)), "11°00.00'N 001°00.00'E");
    }

    #[test]
    fn angles_wrap() {
        assert_eq!(norm_deg(-10.0), 350.0);
        assert_eq!(norm_deg(720.0), 0.0);
        assert_eq!(angle_diff(10.0, 350.0), 20.0);
        assert_eq!(angle_diff(350.0, 10.0), -20.0);
        assert_eq!(normalize_lon(190.0), -170.0);
        assert_eq!(normalize_lon(-190.0), 170.0);
    }
}
