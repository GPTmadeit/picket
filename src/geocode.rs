//! Turning what you type into a position: coordinates are read locally; anything else is looked
//! up once on OpenStreetMap's Nominatim (with Photon as a fallback).

use crate::geo::LatLon;
use anyhow::{Context, Result, bail};
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub pos: LatLon,
    /// Short, for the header: town and state or country. Never the street address.
    pub label: String,
}

/// Reads "39.74, -104.99", "39.74 -104.99", "39.74N 104.99W" and degree-minute-second forms.
pub fn parse_coords(s: &str) -> Option<LatLon> {
    let t = s.trim().to_ascii_uppercase().replace(['°', '\'', '"', '′', '″', 'º'], " ");
    let has_hemi = t.contains(['N', 'S', 'E', 'W']);
    let mut groups: Vec<(Vec<f64>, Option<char>)> = vec![(vec![], None)];
    let mut num = String::new();
    let flush = |num: &mut String, groups: &mut Vec<(Vec<f64>, Option<char>)>| -> Option<()> {
        if !num.is_empty() {
            let v: f64 = num.parse().ok()?;
            groups.last_mut()?.0.push(v);
            num.clear();
        }
        Some(())
    };
    for ch in t.chars() {
        match ch {
            '0'..='9' | '.' => num.push(ch),
            '-' | '+' if num.is_empty() => num.push(ch),
            'N' | 'S' | 'E' | 'W' => {
                flush(&mut num, &mut groups)?;
                groups.last_mut()?.1 = Some(ch);
                groups.push((vec![], None));
            }
            ',' | ';' => {
                flush(&mut num, &mut groups)?;
                if !groups.last()?.0.is_empty() {
                    groups.push((vec![], None));
                }
            }
            ' ' | '\t' => {
                flush(&mut num, &mut groups)?;
                // Without hemisphere letters or commas, a space separates the two numbers.
                if !has_hemi && !s.contains([',', ';']) && !groups.last()?.0.is_empty() {
                    groups.push((vec![], None));
                }
            }
            _ => return None,
        }
    }
    flush(&mut num, &mut groups)?;
    groups.retain(|g| !g.0.is_empty());
    if groups.len() != 2 {
        return None;
    }
    let value = |(parts, hemi): &(Vec<f64>, Option<char>)| -> Option<(f64, Option<char>)> {
        if parts.is_empty() || parts.len() > 3 {
            return None;
        }
        let sign = if parts[0] < 0.0 || parts[0].to_bits() == (-0.0f64).to_bits() { -1.0 } else { 1.0 };
        let mut v = parts[0].abs();
        for (i, p) in parts.iter().enumerate().skip(1) {
            if *p < 0.0 || *p >= 60.0 {
                return None;
            }
            v += p / 60f64.powi(i as i32);
        }
        let v = match hemi {
            Some('S' | 'W') => -v,
            _ => sign * v,
        };
        Some((v, *hemi))
    };
    let (a, ha) = value(&groups[0])?;
    let (b, hb) = value(&groups[1])?;
    let (lat, lon) = match (ha, hb) {
        (Some('E' | 'W'), Some('N' | 'S')) => (b, a),
        (Some('N' | 'S'), Some('N' | 'S')) | (Some('E' | 'W'), Some('E' | 'W')) => return None,
        _ => (a, b),
    };
    let p = LatLon::new(lat, lon);
    p.is_valid().then_some(p)
}

const US_STATES: &[(&str, &str)] = &[
    ("Alabama", "AL"), ("Alaska", "AK"), ("Arizona", "AZ"), ("Arkansas", "AR"), ("California", "CA"),
    ("Colorado", "CO"), ("Connecticut", "CT"), ("Delaware", "DE"), ("District of Columbia", "DC"), ("Florida", "FL"),
    ("Georgia", "GA"), ("Hawaii", "HI"), ("Idaho", "ID"), ("Illinois", "IL"), ("Indiana", "IN"), ("Iowa", "IA"),
    ("Kansas", "KS"), ("Kentucky", "KY"), ("Louisiana", "LA"), ("Maine", "ME"), ("Maryland", "MD"),
    ("Massachusetts", "MA"), ("Michigan", "MI"), ("Minnesota", "MN"), ("Mississippi", "MS"), ("Missouri", "MO"),
    ("Montana", "MT"), ("Nebraska", "NE"), ("Nevada", "NV"), ("New Hampshire", "NH"), ("New Jersey", "NJ"),
    ("New Mexico", "NM"), ("New York", "NY"), ("North Carolina", "NC"), ("North Dakota", "ND"), ("Ohio", "OH"),
    ("Oklahoma", "OK"), ("Oregon", "OR"), ("Pennsylvania", "PA"), ("Rhode Island", "RI"), ("South Carolina", "SC"),
    ("South Dakota", "SD"), ("Tennessee", "TN"), ("Texas", "TX"), ("Utah", "UT"), ("Vermont", "VT"), ("Virginia", "VA"),
    ("Washington", "WA"), ("West Virginia", "WV"), ("Wisconsin", "WI"), ("Wyoming", "WY"), ("Puerto Rico", "PR"),
];

/// "Denver, CO" for the US, "Bremen, Germany" elsewhere.
pub fn short_label(locality: Option<&str>, state: Option<&str>, country: Option<&str>, country_code: Option<&str>) -> String {
    let us = country_code.is_some_and(|c| c.eq_ignore_ascii_case("us"));
    let region = if us {
        state.map(|s| US_STATES.iter().find(|(n, _)| n.eq_ignore_ascii_case(s)).map(|(_, a)| a.to_string()).unwrap_or_else(|| s.to_string()))
    } else {
        country.map(str::to_string).or(state.map(str::to_string))
    };
    match (locality, region) {
        (Some(l), Some(r)) if l != r => format!("{l}, {r}"),
        (Some(l), _) => l.to_string(),
        (None, Some(r)) => r,
        (None, None) => "AO".into(),
    }
}

pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn nominatim(agent: &ureq::Agent, q: &str) -> Result<Option<Place>> {
    let url = format!("https://nominatim.openstreetmap.org/search?format=jsonv2&limit=1&addressdetails=1&q={}", url_encode(q));
    let v: Value = serde_json::from_str(&agent.get(&url).call()?.into_string()?)?;
    let Some(hit) = v.as_array().and_then(|a| a.first()) else { return Ok(None) };
    let num = |k: &str| hit.get(k).and_then(|x| x.as_str().and_then(|s| s.parse::<f64>().ok()).or(x.as_f64()));
    let (Some(lat), Some(lon)) = (num("lat"), num("lon")) else { return Ok(None) };
    let a = hit.get("address");
    let field = |k: &str| a.and_then(|a| a.get(k)).and_then(Value::as_str);
    let locality = ["city", "town", "village", "hamlet", "municipality", "suburb", "county"].iter().find_map(|k| field(k));
    let label = short_label(locality, field("state"), field("country"), field("country_code"));
    Ok(Some(Place { pos: LatLon::new(lat, lon), label }))
}

fn photon(agent: &ureq::Agent, q: &str) -> Result<Option<Place>> {
    let url = format!("https://photon.komoot.io/api/?limit=1&q={}", url_encode(q));
    let v: Value = serde_json::from_str(&agent.get(&url).call()?.into_string()?)?;
    let Some(feat) = v.get("features").and_then(Value::as_array).and_then(|a| a.first()) else { return Ok(None) };
    let c = feat.pointer("/geometry/coordinates").and_then(Value::as_array);
    let (Some(lon), Some(lat)) = (c.and_then(|c| c.first()).and_then(Value::as_f64), c.and_then(|c| c.get(1)).and_then(Value::as_f64)) else {
        return Ok(None);
    };
    let p = feat.get("properties");
    let field = |k: &str| p.and_then(|p| p.get(k)).and_then(Value::as_str);
    let locality = ["city", "town", "village", "district", "county", "name"].iter().find_map(|k| field(k));
    let label = short_label(locality, field("state"), field("country"), field("countrycode"));
    Ok(Some(Place { pos: LatLon::new(lat, lon), label }))
}

/// Coordinates are taken as they are; anything else goes to the geocoders.
pub fn resolve(q: &str) -> Result<Place> {
    let q = q.trim();
    if q.is_empty() {
        bail!("type an address, a place, or coordinates");
    }
    if let Some(pos) = parse_coords(q) {
        return Ok(Place { pos, label: format!("{:.2}, {:.2}", pos.lat, pos.lon) });
    }
    let agent = crate::feed::agent();
    let mut why = String::new();
    for (name, f) in [("Nominatim", nominatim as fn(&ureq::Agent, &str) -> Result<Option<Place>>), ("Photon", photon)] {
        match f(&agent, q) {
            Ok(Some(p)) if p.pos.is_valid() => return Ok(p),
            Ok(_) => why = format!("{name} found nothing for that"),
            Err(e) => why = format!("{name}: {e}"),
        }
    }
    Err(anyhow::anyhow!(why)).context("couldn't find that place")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ll(s: &str) -> (f64, f64) {
        let p = parse_coords(s).unwrap_or_else(|| panic!("{s} should parse"));
        ((p.lat * 1e4).round() / 1e4, (p.lon * 1e4).round() / 1e4)
    }

    #[test]
    fn coordinates_in_the_usual_forms() {
        assert_eq!(ll("39.7392, -104.9903"), (39.7392, -104.9903));
        assert_eq!(ll("39.7392 -104.9903"), (39.7392, -104.9903));
        assert_eq!(ll("  39.7392,-104.9903 "), (39.7392, -104.9903));
        assert_eq!(ll("39.7392N 104.9903W"), (39.7392, -104.9903));
        assert_eq!(ll("39.7392 N, 104.9903 W"), (39.7392, -104.9903));
        assert_eq!(ll("104.9903W 39.7392N"), (39.7392, -104.9903), "longitude first, with letters");
        assert_eq!(ll("39°44'21\"N 104°59'25\"W"), (39.7392, -104.9903));
        assert_eq!(ll("33°52.5'S 151°12.6'E"), (-33.875, 151.21));
        assert_eq!(ll("-0.5, 0"), (-0.5, 0.0));
    }

    #[test]
    fn addresses_are_not_coordinates() {
        for s in ["1600 Pennsylvania Ave NW, Washington DC", "Denver", "12345", "91.0, 10.0", "10, 200", "", "1 2 3", "39N 40N"] {
            assert!(parse_coords(s).is_none(), "{s}");
        }
    }

    #[test]
    fn labels_stay_short_and_skip_the_street() {
        assert_eq!(short_label(Some("Denver"), Some("Colorado"), Some("United States"), Some("us")), "Denver, CO");
        assert_eq!(short_label(Some("Bremen"), Some("Bremen"), Some("Germany"), Some("de")), "Bremen, Germany");
        assert_eq!(short_label(None, Some("Texas"), Some("United States"), Some("us")), "TX");
        assert_eq!(short_label(None, None, None, None), "AO");
    }

    #[test]
    fn query_encoding() {
        assert_eq!(url_encode("1600 Pennsylvania Ave, DC"), "1600+Pennsylvania+Ave%2C+DC");
        assert_eq!(url_encode("Zürich"), "Z%C3%BCrich");
    }
}
