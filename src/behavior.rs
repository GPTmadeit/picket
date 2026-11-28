//! What aircraft are doing, read from their tracks: orbiting on station, flying in formation,
//! or refuelling from a tanker. Worked out every couple of seconds for the tracks in view.

use crate::geo::{self, LatLon};
use crate::milinfo::Role;
use crate::tracks::Track;
use std::collections::HashMap;

/// Pairs closer than this, at about the same height and heading, fly together.
const FORMATION_NM: f64 = 1.5;
const FORMATION_FT: i32 = 2000;
/// A receiver behind a tanker is closer still.
const AAR_NM: f64 = 1.2;
const AAR_FT: i32 = 1500;
const SAME_HEADING: f64 = 25.0;
/// Turned this far, one way, within the history: it's going round.
const ORBIT_DEG: f64 = 300.0;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doing {
    /// Orbiting: true clockwise.
    pub orbit: Option<bool>,
    /// Flying with these others (not counting a tanker it's refuelling from).
    pub flight: Vec<String>,
    /// Refuelling: for a tanker, its receivers; for a receiver, its tanker.
    pub aar: Vec<String>,
    /// Coming in to (true) or climbing away from (false) a military airfield, by name.
    pub field: Option<(bool, String)>,
}

impl Doing {
    pub fn is_empty(&self) -> bool {
        self.orbit.is_none() && self.flight.is_empty() && self.aar.is_empty() && self.field.is_none()
    }

    /// A few letters for the scope's data tag.
    pub fn tag(&self) -> Option<String> {
        if !self.aar.is_empty() {
            Some("AAR".into())
        } else if !self.flight.is_empty() {
            Some(format!("FLT{}", self.flight.len() + 1))
        } else if let Some((inbound, _)) = &self.field {
            Some(if *inbound { "APP".into() } else { "DEP".into() })
        } else {
            self.orbit.map(|_| "ORB".into())
        }
    }

    /// In words, for the track card.
    pub fn words(&self, ident: impl Fn(&str) -> String) -> String {
        let mut parts = vec![];
        if !self.aar.is_empty() {
            let who: Vec<String> = self.aar.iter().map(|h| ident(h)).collect();
            parts.push(format!("REFUELLING · {}", who.join(" ")));
        }
        if !self.flight.is_empty() {
            let who: Vec<String> = self.flight.iter().map(|h| ident(h)).collect();
            parts.push(format!("FLIGHT OF {} · {}", self.flight.len() + 1, who.join(" ")));
        }
        if let Some((inbound, name)) = &self.field {
            parts.push(format!("{} {}", if *inbound { "APPROACH" } else { "DEPARTED" }, name.to_uppercase()));
        }
        if let Some(cw) = self.orbit {
            parts.push(format!("ORBITING {}", if cw { "CW" } else { "CCW" }));
        }
        parts.join("  ")
    }

    /// Extra weight in the "most notable" ranking.
    pub fn score(&self) -> u32 {
        (if self.aar.is_empty() { 0 } else { 25 }) + (if self.flight.is_empty() { 0 } else { 10 }) + (if self.orbit.is_some() { 10 } else { 0 }) + (if self.field.is_some() { 5 } else { 0 })
    }
}

/// Net turn over the track's history, in degrees (positive is clockwise).
pub fn net_turn(hist: &[LatLon]) -> f64 {
    let mut total = 0.0;
    let mut last_brg: Option<f64> = None;
    let mut from = match hist.first() {
        Some(p) => *p,
        None => return 0.0,
    };
    for p in &hist[1..] {
        let (d, brg) = geo::range_bearing(from, *p);
        // Skip jitter: a heading needs a little distance to mean anything.
        if d < 0.25 {
            continue;
        }
        if let Some(b) = last_brg {
            total += geo::angle_diff(brg, b);
        }
        last_brg = Some(brg);
        from = *p;
    }
    total
}

/// A military airfield: where, and what it's called.
pub struct Field {
    pub pos: LatLon,
    pub name: String,
}

/// Low, descending and pointed at a field within 40 NM: on approach to it. Low, climbing and
/// heading away from one within 30 NM: just departed it. The nearest such field wins.
pub fn field_for(pos: LatLon, alt: i32, vrate: i32, trk: f64, fields: &[Field]) -> Option<(bool, String)> {
    if !(0..=12_000).contains(&alt) {
        return None;
    }
    let inbound = vrate <= -300;
    let outbound = vrate >= 300;
    if !inbound && !outbound {
        return None;
    }
    let mut best: Option<(f64, &Field)> = None;
    for f in fields {
        let (d, brg_to) = geo::range_bearing(pos, f.pos);
        if d < 0.5 || d > if inbound { 40.0 } else { 30.0 } {
            continue;
        }
        // A 3° glide path loses about 320 ft a mile; allow a generous margin above it.
        if inbound && alt as f64 > d * 450.0 + 3000.0 {
            continue;
        }
        if outbound && alt as f64 > d * 700.0 + 3000.0 {
            continue;
        }
        let aim = if inbound { brg_to } else { geo::norm_deg(brg_to + 180.0) };
        if geo::angle_diff(trk, aim).abs() > if inbound { 20.0 } else { 30.0 } {
            continue;
        }
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, f));
        }
    }
    best.map(|(_, f)| (inbound, f.name.clone()))
}

struct Air<'a> {
    hex: &'a str,
    pos: LatLon,
    alt: i32,
    trk: f64,
    tanker: bool,
}

/// Works out what each airborne track is doing. Only tracks in `hexes` are considered.
pub fn assess(tracks: &HashMap<String, Track>, hexes: &[(&str, LatLon)], fields: &[Field], now: f64) -> HashMap<String, Doing> {
    let mut out: HashMap<String, Doing> = HashMap::new();
    let mut air: Vec<Air> = vec![];
    for (hex, pos) in hexes {
        let Some(t) = tracks.get(*hex) else { continue };
        if t.is_sea() || t.on_ground() || t.is_stale(now) {
            continue;
        }
        let (Some(gs), Some(trk), Some(alt)) = (t.c.gs, t.c.track, t.alt_ft()) else { continue };
        if gs < 80.0 {
            continue;
        }
        let pts: Vec<LatLon> = t.hist.iter().map(|h| h.pos).collect();
        if pts.len() >= 8 {
            let turn = net_turn(&pts);
            if turn.abs() >= ORBIT_DEG {
                out.entry(hex.to_string()).or_default().orbit = Some(turn > 0.0);
            }
        }
        if let Some(f) = t.c.vrate.and_then(|vr| field_for(*pos, alt, vr, trk, fields)) {
            out.entry(hex.to_string()).or_default().field = Some(f);
        }
        air.push(Air { hex, pos: *pos, alt, trk, tanker: t.info.role == Role::Tanker });
    }
    for i in 0..air.len() {
        for j in i + 1..air.len() {
            let (a, b) = (&air[i], &air[j]);
            if geo::angle_diff(a.trk, b.trk).abs() > SAME_HEADING {
                continue;
            }
            let (d, _) = geo::range_bearing(a.pos, b.pos);
            let dz = (a.alt - b.alt).abs();
            if (a.tanker ^ b.tanker) && d <= AAR_NM && dz <= AAR_FT {
                out.entry(a.hex.to_string()).or_default().aar.push(b.hex.to_string());
                out.entry(b.hex.to_string()).or_default().aar.push(a.hex.to_string());
            } else if d <= FORMATION_NM && dz <= FORMATION_FT {
                out.entry(a.hex.to_string()).or_default().flight.push(b.hex.to_string());
                out.entry(b.hex.to_string()).or_default().flight.push(a.hex.to_string());
            }
        }
    }
    for d in out.values_mut() {
        d.flight.sort();
        d.aar.sort();
    }
    out.retain(|_, d| !d.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn circles_turn_and_lines_dont() {
        let c = LatLon::new(40.0, -100.0);
        let circle: Vec<LatLon> = (0..40).map(|i| geo::destination(c, i as f64 * 10.0, 10.0)).collect();
        let t = net_turn(&circle);
        assert!(t > 330.0, "clockwise circle: {t}");
        let back: Vec<LatLon> = circle.iter().rev().copied().collect();
        assert!(net_turn(&back) < -330.0);
        let line: Vec<LatLon> = (0..40).map(|i| geo::destination(c, 45.0, i as f64 * 2.0)).collect();
        assert!(net_turn(&line).abs() < 5.0);
        // A zigzag doesn't add up to an orbit.
        let zig: Vec<LatLon> = (0..40).map(|i| geo::destination(geo::destination(c, 0.0, i as f64 * 2.0), 90.0, (i % 2) as f64)).collect();
        assert!(net_turn(&zig).abs() < 120.0, "{}", net_turn(&zig));
    }

    #[test]
    fn approaches_and_departures() {
        let base = LatLon::new(52.4, 0.56);
        let fields = vec![Field { pos: base, name: "RAF Lakenheath".into() }];
        // 15 NM west of the field, heading east, descending through 5000 ft.
        let p = geo::destination(base, 270.0, 15.0);
        assert_eq!(field_for(p, 5000, -800, 90.0, &fields), Some((true, "RAF Lakenheath".into())));
        assert_eq!(field_for(p, 5000, -800, 180.0, &fields), None, "not pointed at it");
        assert_eq!(field_for(p, 30000, -800, 90.0, &fields), None, "far too high for an approach");
        assert_eq!(field_for(p, 5000, 0, 90.0, &fields), None, "level");
        // Climbing away to the west.
        assert_eq!(field_for(p, 4000, 1500, 270.0, &fields), Some((false, "RAF Lakenheath".into())));
    }

    #[test]
    fn tags() {
        let d = Doing { orbit: Some(true), flight: vec!["b".into()], aar: vec![], field: None };
        assert_eq!(d.tag().as_deref(), Some("FLT2"));
        assert_eq!(d.words(|h| h.to_uppercase()), "FLIGHT OF 2 · B  ORBITING CW");
        assert!(Doing::default().tag().is_none());
    }
}
