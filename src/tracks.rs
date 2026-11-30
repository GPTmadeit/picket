//! Tracks: contacts remembered across feed updates, with history, dead reckoning and the
//! sweep's "paint" (where and when the beam last lit each one up).

use crate::feed::{Altitude, Contact, Snapshot};
use crate::geo::{self, LatLon};
use crate::milinfo::{self, TypeInfo};
use std::collections::{HashMap, VecDeque};

/// Dead reckoning stops after this long without a position; the track is then shown as stale.
pub const COAST_LIMIT_S: f64 = 60.0;
/// A track that stops appearing in the feed is dropped after this long.
pub const DROP_AFTER_S: f64 = 150.0;
/// Twenty minutes: long enough to see a tanker go once round its racetrack.
const HISTORY_S: f64 = 1200.0;
/// Ships are slower and AIS coverage is patchier: a moored ship reports every three minutes and
/// a ship between receivers can go quiet for longer. So they go stale later, dead-reckon for up
/// to ten minutes and keep an hour of history.
pub const SEA_STALE_S: f64 = 900.0;
const SEA_COAST_S: f64 = 600.0;
const SEA_HISTORY_S: f64 = 3600.0;

fn classify(c: &Contact) -> TypeInfo {
    if c.is_drone() {
        return TypeInfo { role: milinfo::Role::Drone, name: None };
    }
    match &c.ship {
        Some(s) => TypeInfo { role: s.role, name: None },
        None => milinfo::classify(c.icao_type.as_deref(), c.desc.as_deref(), c.category.as_deref()),
    }
}

fn notable(c: &Contact) -> Option<&'static str> {
    if c.is_sea() || c.is_drone() { None } else { milinfo::notable(c.icao_type.as_deref(), c.callsign.as_deref(), &c.hex) }
}

fn country(c: &Contact) -> Option<&'static str> {
    match &c.ship {
        Some(s) => crate::naval::country_of_mmsi(s.mmsi),
        None if c.is_drone() => None,
        None => milinfo::country_of(&c.hex),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HistPt {
    pub t: f64,
    pub pos: LatLon,
    pub alt: Option<i32>,
}

#[derive(Clone, Copy, Debug)]
pub struct Paint {
    pub pos: LatLon,
    pub t: f64,
}

pub struct Track {
    pub c: Contact,
    pub info: TypeInfo,
    pub country: Option<&'static str>,
    /// A rare, strategic or VIP aircraft (`milinfo::notable`).
    pub notable: Option<&'static str>,
    pub notable_alerted: bool,
    pub hist: VecDeque<HistPt>,
    pub first_seen: f64,
    /// When the track last appeared in a feed snapshot.
    pub last_listed: f64,
    pub painted: Option<Paint>,
    pub announced: bool,
    pub close_alerted: bool,
    pub emergency_alerted: bool,
    /// `osint::Flag` bits that hold now, and the ones already logged.
    pub flags: u16,
    pub flags_said: u16,
    /// When the position last jumped further than the contact could travel.
    pub jump_at: Option<f64>,
    pub jump_nm: f64,
    /// A ship's earlier name, when it changed while tracked.
    pub renamed_from: Option<String>,
    /// The watchlist entry this matches, and whether that's been announced.
    pub watched: Option<String>,
    pub watch_alerted: bool,
}

impl Track {
    fn new(c: Contact, now: f64) -> Track {
        let info = classify(&c);
        let country = country(&c);
        let notable = notable(&c);
        let mut t = Track {
            c,
            info,
            country,
            notable,
            notable_alerted: false,
            hist: VecDeque::new(),
            first_seen: now,
            last_listed: now,
            painted: None,
            announced: false,
            close_alerted: false,
            emergency_alerted: false,
            flags: 0,
            flags_said: 0,
            jump_at: None,
            jump_nm: 0.0,
            renamed_from: None,
            watched: None,
            watch_alerted: false,
        };
        t.record();
        t.flags = crate::osint::assess(&t);
        t
    }

    fn update(&mut self, c: Contact, now: f64) {
        let reclassify = c.icao_type != self.c.icao_type || c.desc != self.c.desc || c.category != self.c.category || c.ship.as_ref().map(|s| s.role) != self.c.ship.as_ref().map(|s| s.role);
        // Keep a position we already had if the new report has none, or an older one.
        let mut c = c;
        // Another feed (your own receiver, say) may not carry what the last one said about who it is.
        if c.domain == self.c.domain {
            c.keep_identity_from(&self.c);
            c.feeds |= self.c.feeds;
        }
        if c.pos.is_none() || c.pos_time < self.c.pos_time {
            c.pos = self.c.pos;
            c.pos_time = self.c.pos_time;
            c.pos_is_last_known = self.c.pos_is_last_known;
        } else if let (Some(p), Some(last), false) = (c.pos, self.hist.back(), c.pos_is_last_known)
            && c.pos_time > last.t
            && let Some(d) = crate::osint::jump(last, p, c.pos_time, &c)
        {
            self.jump_at = Some(c.pos_time);
            self.jump_nm = d;
        }
        if c.ship.is_some()
            && let (Some(old), Some(new)) = (&self.c.callsign, &c.callsign)
            && !old.eq_ignore_ascii_case(new)
        {
            self.renamed_from = Some(old.clone());
        }
        self.c = c;
        self.notable = notable(&self.c);
        if reclassify {
            self.info = classify(&self.c);
        }
        self.last_listed = now;
        self.record();
        self.flags = crate::osint::assess(self);
    }

    fn record(&mut self) {
        let Some(pos) = self.c.pos else { return };
        let t = self.c.pos_time;
        if let Some(last) = self.hist.back()
            && (t - last.t < 4.0 || last.pos == pos)
        {
            return;
        }
        self.hist.push_back(HistPt { t, pos, alt: self.alt_ft() });
        let keep = if self.is_sea() { SEA_HISTORY_S } else { HISTORY_S };
        while self.hist.front().is_some_and(|h| t - h.t > keep) {
            self.hist.pop_front();
        }
    }

    pub fn is_sea(&self) -> bool {
        self.c.is_sea()
    }

    pub fn is_drone(&self) -> bool {
        self.c.is_drone()
    }

    pub fn alt_ft(&self) -> Option<i32> {
        if self.is_sea() {
            return None;
        }
        match self.c.alt {
            Some(Altitude::Feet(a)) => Some(a),
            Some(Altitude::Ground) => Some(0),
            None => self.c.alt_geom,
        }
    }

    pub fn on_ground(&self) -> bool {
        self.c.alt == Some(Altitude::Ground)
    }

    /// Seconds since the last position fix.
    pub fn pos_age(&self, now: f64) -> f64 {
        (now - self.c.pos_time).max(0.0)
    }

    pub fn is_stale(&self, now: f64) -> bool {
        self.pos_age(now) > if self.is_sea() { SEA_STALE_S } else { COAST_LIMIT_S } || self.c.pos_is_last_known
    }

    /// Where it probably is now: the last fix, carried forward along its track for up to a minute
    /// (ten for a ship).
    pub fn estimate(&self, now: f64) -> Option<LatLon> {
        let p = self.c.pos?;
        let (limit, min_speed) = if self.is_sea() { (SEA_COAST_S, 0.5) } else { (COAST_LIMIT_S, 1.0) };
        let dt = self.pos_age(now).min(limit);
        match (self.c.gs, self.c.track) {
            (Some(gs), Some(trk)) if gs > min_speed && !self.on_ground() && !self.c.pos_is_last_known => Some(geo::destination(p, trk, gs * dt / 3600.0)),
            _ => Some(p),
        }
    }

    /// The slowest speed that's worth a velocity leader or a closest-approach estimate.
    pub fn moving_speed(&self) -> f64 {
        if self.is_sea() { 2.0 } else { 30.0 }
    }

    /// What the list shows in its altitude column: hundreds of feet, GND, or for a ship its state.
    pub fn alt_column(&self) -> String {
        if let Some(s) = &self.c.ship {
            return crate::naval::nav_status_short(s.nav_status, self.c.gs).to_string();
        }
        if self.on_ground() {
            return "GND".into();
        }
        self.alt_ft().map(|a| format!("{:03}", (a.max(0) + 50) / 100)).unwrap_or("---".into())
    }

    /// Altitude in words for logs and alerts; ships say what they're doing instead.
    pub fn alt_words(&self) -> String {
        if let Some(s) = &self.c.ship {
            return match (s.nav_status.and_then(crate::naval::nav_status_text), self.c.gs) {
                (Some(t), _) if s.nav_status != Some(0) => t.to_string(),
                (_, Some(v)) => format!("{v:.0}KT"),
                _ => "AT SEA".into(),
            };
        }
        crate::app::alt_text(self.alt_ft(), self.on_ground())
    }

    pub fn emergency(&self) -> Option<String> {
        if let Some(sq) = self.c.squawk.as_deref()
            && let Some(what) = milinfo::emergency_squawk(sq)
        {
            return Some(format!("SQUAWK {sq} {what}"));
        }
        self.c.emergency.as_ref().map(|e| format!("EMERGENCY {}", e.to_uppercase()))
    }

    pub fn type_label(&self) -> String {
        self.c.icao_type.clone().unwrap_or_else(|| self.info.role.code().to_string())
    }

    /// The list's type column: the ICAO designator, or SHIP.
    pub fn type_column(&self) -> String {
        if self.is_sea() { "SHIP".into() } else { self.type_label() }
    }

    /// Long type name: the feed's description, else ours, else the designator.
    pub fn type_name(&self) -> String {
        if let Some(d) = &self.c.desc {
            return d.clone();
        }
        if let Some(n) = self.info.name {
            return n.to_string();
        }
        self.c.icao_type.clone().unwrap_or_else(|| "UNKNOWN TYPE".into())
    }
}

/// Closest point of approach to `home` if the track holds its course: (miles, seconds from now).
/// Anything slower than `min_kt` counts as not going anywhere.
pub fn cpa(pos: LatLon, gs_kt: f64, track_deg: f64, home: LatLon, min_kt: f64) -> Option<(f64, f64)> {
    if gs_kt < min_kt.max(0.1) {
        return None;
    }
    let p = geo::Projection::new(home);
    let (x, y) = p.forward(pos.lat, pos.lon)?;
    let v = (gs_kt * track_deg.to_radians().sin() / 3600.0, gs_kt * track_deg.to_radians().cos() / 3600.0);
    let vv = v.0 * v.0 + v.1 * v.1;
    let t = -(x * v.0 + y * v.1) / vv;
    if t <= 0.0 {
        return None;
    }
    let (cx, cy) = (x + v.0 * t, y + v.1 * t);
    Some((cx.hypot(cy), t))
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    New(String),
    Lost(String),
}

#[derive(Default)]
pub struct Tracks {
    pub map: HashMap<String, Track>,
}

impl Tracks {
    /// Folds in a snapshot. Returns which tracks are new; dropping happens in `expire`.
    pub fn apply(&mut self, snap: Snapshot, now: f64) -> Vec<Change> {
        let mut changes = Vec::new();
        for c in snap.contacts {
            match self.map.get_mut(&c.hex) {
                Some(t) => t.update(c, now),
                None => {
                    changes.push(Change::New(c.hex.clone()));
                    self.map.insert(c.hex.clone(), Track::new(c, now));
                }
            }
        }
        changes
    }

    pub fn expire(&mut self, now: f64) -> Vec<Change> {
        let gone: Vec<String> = self.map.iter().filter(|(_, t)| now - t.last_listed > DROP_AFTER_S).map(|(h, _)| h.clone()).collect();
        for h in &gone {
            self.map.remove(h);
        }
        gone.into_iter().map(Change::Lost).collect()
    }

    pub fn get(&self, hex: &str) -> Option<&Track> {
        self.map.get(hex)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::Snapshot;

    fn contact(hex: &str, lat: f64, lon: f64, t: f64) -> Contact {
        let mut c = Contact::blank(hex);
        c.pos = Some(LatLon::new(lat, lon));
        c.pos_time = t;
        c.seen_time = t;
        c.gs = Some(360.0);
        c.track = Some(90.0);
        c.alt = Some(Altitude::Feet(25000));
        c
    }

    fn snap(cs: Vec<Contact>) -> Snapshot {
        Snapshot { contacts: cs, statuses: vec![], at: 0.0, covers: &[crate::feed::Domain::Air, crate::feed::Domain::Sea] }
    }

    #[test]
    fn dead_reckoning_moves_along_track_and_stops_after_a_minute() {
        let mut ts = Tracks::default();
        ts.apply(snap(vec![contact("a", 0.0, 0.0, 1000.0)]), 1000.0);
        let t = ts.get("a").unwrap();
        let p = t.estimate(1010.0).unwrap();
        let (d, b) = geo::range_bearing(LatLon::new(0.0, 0.0), p);
        assert!((d - 1.0).abs() < 1e-6, "360 kt for 10 s is 1 NM, got {d}");
        assert!((b - 90.0).abs() < 1e-6);
        let far = t.estimate(1000.0 + 600.0).unwrap();
        let (d, _) = geo::range_bearing(LatLon::new(0.0, 0.0), far);
        assert!((d - 6.0).abs() < 1e-6, "coasting is capped at 60 s");
        assert!(t.is_stale(1000.0 + 61.0));
        assert!(!t.is_stale(1000.0 + 30.0));
    }

    #[test]
    fn new_tracks_are_reported_once_and_dropped_after_silence() {
        let mut ts = Tracks::default();
        assert_eq!(ts.apply(snap(vec![contact("a", 0.0, 0.0, 0.0)]), 0.0), vec![Change::New("a".into())]);
        assert!(ts.apply(snap(vec![contact("a", 0.0, 0.1, 5.0)]), 5.0).is_empty());
        assert!(ts.expire(100.0).is_empty());
        assert_eq!(ts.expire(5.0 + DROP_AFTER_S + 1.0), vec![Change::Lost("a".into())]);
        assert!(ts.get("a").is_none());
    }

    #[test]
    fn an_update_without_a_position_keeps_the_old_one() {
        let mut ts = Tracks::default();
        ts.apply(snap(vec![contact("a", 10.0, 10.0, 0.0)]), 0.0);
        let mut c = Contact::blank("a");
        c.squawk = Some("7700".into());
        ts.apply(snap(vec![c]), 5.0);
        let t = ts.get("a").unwrap();
        assert_eq!(t.c.pos, Some(LatLon::new(10.0, 10.0)));
        assert_eq!(t.emergency().as_deref(), Some("SQUAWK 7700 EMERGENCY"));
    }

    #[test]
    fn history_thins_close_fixes() {
        let mut ts = Tracks::default();
        ts.apply(snap(vec![contact("a", 0.0, 0.0, 0.0)]), 0.0);
        for (i, t) in [1.0, 2.0, 5.0, 6.0, 10.0].iter().enumerate() {
            ts.apply(snap(vec![contact("a", 0.0, 0.01 * (i + 1) as f64, *t)]), *t);
        }
        let h: Vec<f64> = ts.get("a").unwrap().hist.iter().map(|p| p.t).collect();
        assert_eq!(h, vec![0.0, 5.0, 10.0]);
    }

    #[test]
    fn closest_point_of_approach() {
        let home = LatLon::new(0.0, 0.0);
        // 60 NM west, flying east at 360 kt: passes overhead in 10 minutes.
        let p = geo::destination(home, 270.0, 60.0);
        let (d, t) = cpa(p, 360.0, 90.0, home, 30.0).unwrap();
        assert!(d < 0.01 && (t - 600.0).abs() < 1.0, "{d} {t}");
        // 10 NM north of that line, it passes 10 NM away.
        let p2 = geo::destination(p, 0.0, 10.0);
        let (d, _) = cpa(p2, 360.0, 90.0, home, 30.0).unwrap();
        assert!((d - 10.0).abs() < 0.05, "{d}");
        // Flying away: no approach.
        assert!(cpa(p, 360.0, 270.0, home, 30.0).is_none());
        // A ship at 12 kt counts when ships are allowed to be slow.
        assert!(cpa(p, 12.0, 90.0, home, 30.0).is_none());
        assert!(cpa(p, 12.0, 90.0, home, 2.0).is_some());
    }

    fn ship(mmsi: &str, lat: f64, lon: f64, t: f64) -> Contact {
        let mut c = contact(mmsi, lat, lon, t);
        c.domain = crate::feed::Domain::Sea;
        c.alt = None;
        c.gs = Some(12.0);
        c.ship = Some(crate::feed::ShipInfo {
            mmsi: mmsi.parse().unwrap(),
            role: milinfo::Role::Warship,
            ship_type: Some(35),
            imo: None,
            dest: None,
            nav_status: Some(0),
            length_m: None,
            beam_m: None,
            heading: None,
        });
        c
    }

    #[test]
    fn ships_go_stale_slowly_and_coast_further() {
        let mut ts = Tracks::default();
        ts.apply(snap(vec![ship("366999001", 0.0, 0.0, 0.0)]), 0.0);
        let t = ts.get("366999001").unwrap();
        assert_eq!(t.info.role, milinfo::Role::Warship);
        assert_eq!(t.country, Some("US"), "from the MMSI");
        assert!(!t.is_stale(300.0), "five minutes is nothing for AIS");
        assert!(t.is_stale(SEA_STALE_S + 1.0));
        let (d, _) = geo::range_bearing(LatLon::new(0.0, 0.0), t.estimate(3600.0).unwrap());
        assert!((d - 2.0).abs() < 1e-6, "12 kt for the ten-minute cap is 2 NM, got {d}");
        assert_eq!(t.alt_ft(), None);
        assert_eq!(t.alt_column(), "U/W");
        assert_eq!(t.type_column(), "SHIP");
        assert_eq!(t.alt_words(), "12KT");
    }
}
