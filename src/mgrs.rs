//! Latitude/longitude to MGRS grid references (WGS84, UTM zones; no polar UPS).

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
const K0: f64 = 0.9996;
const BANDS: &[u8] = b"CDEFGHJKLMNPQRSTUVWX";
const ROWS: &[u8] = b"ABCDEFGHJKLMNPQRSTUV";
const COLS: [&[u8]; 3] = [b"STUVWXYZ", b"ABCDEFGH", b"JKLMNPQR"];

pub fn utm_zone(lat: f64, lon: f64) -> u32 {
    let mut z = (((lon + 180.0) / 6.0).floor() as i32 + 1).clamp(1, 60);
    if (56.0..64.0).contains(&lat) && (3.0..12.0).contains(&lon) {
        z = 32;
    }
    if (72.0..=84.0).contains(&lat) {
        z = match lon {
            l if (0.0..9.0).contains(&l) => 31,
            l if (9.0..21.0).contains(&l) => 33,
            l if (21.0..33.0).contains(&l) => 35,
            l if (33.0..42.0).contains(&l) => 37,
            _ => z,
        };
    }
    z as u32
}

/// (zone, easting, northing) in metres, with the usual false easting/northing.
pub fn to_utm(lat: f64, lon: f64) -> (u32, f64, f64) {
    let zone = utm_zone(lat, lon);
    let lon0 = (zone as f64 - 1.0) * 6.0 - 180.0 + 3.0;
    let n = F / (2.0 - F);
    let big_a = A / (1.0 + n) * (1.0 + n * n / 4.0 + n.powi(4) / 64.0);
    let alpha = [
        n / 2.0 - 2.0 * n * n / 3.0 + 5.0 * n.powi(3) / 16.0,
        13.0 * n * n / 48.0 - 3.0 * n.powi(3) / 5.0,
        61.0 * n.powi(3) / 240.0,
    ];
    let e = 2.0 * n.sqrt() / (1.0 + n);
    let phi = lat.to_radians();
    let lam = (lon - lon0).to_radians();
    let sp = phi.sin();
    let t = (sp.atanh() - e * (e * sp).atanh()).sinh();
    let xi = t.atan2(lam.cos());
    let eta = (lam.sin() / (1.0 + t * t).sqrt()).atanh();
    let mut east = eta;
    let mut north = xi;
    for (j, a) in alpha.iter().enumerate() {
        let k = 2.0 * (j as f64 + 1.0);
        east += a * (k * xi).cos() * (k * eta).sinh();
        north += a * (k * xi).sin() * (k * eta).cosh();
    }
    let easting = 500_000.0 + K0 * big_a * east;
    let mut northing = K0 * big_a * north;
    if lat < 0.0 {
        northing += 10_000_000.0;
    }
    (zone, easting, northing)
}

/// "13S ED 00831 98811" (1 m), or None outside the UTM latitudes.
pub fn to_mgrs(lat: f64, lon: f64) -> Option<String> {
    if !(-80.0..=84.0).contains(&lat) || !lon.is_finite() || lon.abs() > 180.0 {
        return None;
    }
    let (zone, e, n) = to_utm(lat, lon);
    let band = BANDS[(((lat + 80.0) / 8.0).floor() as usize).min(BANDS.len() - 1)] as char;
    let col_set = COLS[(zone % 3) as usize];
    let col = col_set[((e / 100_000.0).floor() as i64 - 1).clamp(0, 7) as usize] as char;
    let mut row_idx = ((n / 100_000.0).floor() as i64).rem_euclid(20);
    if zone % 2 == 0 {
        row_idx = (row_idx + 5) % 20;
    }
    let row = ROWS[row_idx as usize] as char;
    let ee = (e.rem_euclid(100_000.0)).floor() as u32;
    let nn = (n.rem_euclid(100_000.0)).floor() as u32;
    Some(format!("{zone:02}{band} {col}{row} {ee:05} {nn:05}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Reference strings from an independent implementation (the `mgrs` Python package).
    const CASES: &[(f64, f64, &str)] = &[
        (38.8895, -77.0353, "18SUJ2347806483"),
        (39.7392, -104.9903, "13SED0083198811"),
        (51.4778, -0.0014, "30UYC0822007224"),
        (-33.8568, 151.2153, "56HLH3490052288"),
        (60.0, 5.0, "32VKM7697958157"),
        (78.2232, 15.6267, "33XWG1427883355"),
        (0.0, 0.0, "31NAA6602100000"),
        (-0.0001, 179.9999, "60MZE3396799988"),
        (64.8378, -147.7164, "06WVS6601290570"),
        (21.3069, -157.8583, "04QFJ1841756542"),
        (-77.85, 166.67, "58CEU3923257811"),
        (83.5, -30.0, "26XMT6210173261"),
        (56.0, 3.5, "32VJH5717419738"),
        (71.99, 25.0, "35WMV3099388962"),
        (72.5, 25.0, "35XMA3288445822"),
        (-45.0, -70.0, "19GDL2118416563"),
        (35.6762, 139.6503, "54SUE7785548874"),
        (1.3521, 103.8198, "48NUG6870049479"),
    ];

    #[test]
    fn matches_reference_grid_references() {
        for &(lat, lon, want) in CASES {
            let got = to_mgrs(lat, lon).unwrap();
            let compact: String = got.split_whitespace().collect();
            // Same zone, band and 100 km square, and within a metre on each axis.
            assert_eq!(&compact[..5], &want[..5], "{lat},{lon}: {got} vs {want}");
            let num = |s: &str| s.parse::<i64>().unwrap();
            assert!((num(&compact[5..10]) - num(&want[5..10])).abs() <= 1, "{lat},{lon} easting: {got} vs {want}");
            assert!((num(&compact[10..15]) - num(&want[10..15])).abs() <= 1, "{lat},{lon} northing: {got} vs {want}");
        }
    }

    #[test]
    fn polar_regions_have_no_utm_reference() {
        assert!(to_mgrs(85.0, 0.0).is_none());
        assert!(to_mgrs(-81.0, 0.0).is_none());
    }

    #[test]
    fn format_is_grouped() {
        assert_eq!(to_mgrs(39.7392, -104.9903).unwrap().len(), "13S ED 00831 98811".len());
    }
}
