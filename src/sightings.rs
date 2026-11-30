//! The sightings log: every military aircraft and ship that came within reach of home, with when,
//! how close and what it was, so a quiet scope can still tell you what passed by while you were
//! away. Kept on this machine only, in ~/.local/state/picket/sightings.jsonl (or next to the
//! settings when $PICKET_CONFIG_DIR is set). It holds ranges and bearings from home, never home.

use crate::geo::LatLon;
use crate::tracks::Track;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

/// A sighting ends once the contact has been out of reach (or unheard) this long; if it comes
/// back later, that's a new sighting.
pub const GAP_S: f64 = 900.0;
/// Older sightings are dropped from the file.
pub const KEEP_DAYS: f64 = 30.0;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Sighting {
    /// ICAO hex, or the ship's MMSI.
    pub id: String,
    /// "air" or "sea".
    pub kind: String,
    pub ident: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typ: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    pub role: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emergency: Option<String>,
    /// Unix seconds.
    pub first: f64,
    pub last: f64,
    /// Closest approach to home: miles, bearing from home, and altitude then (aircraft).
    pub min_nm: f64,
    pub min_brg: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_alt: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_alt: Option<i32>,
}

impl Sighting {
    fn from_track(t: &Track, range: f64, brg: f64, now: f64) -> Sighting {
        Sighting {
            id: t.c.ship.as_ref().map(|s| s.mmsi.to_string()).unwrap_or_else(|| t.c.hex.clone()),
            kind: kind_of(t).into(),
            ident: t.c.ident(),
            typ: if t.is_sea() { None } else { t.c.icao_type.clone() },
            desc: Some(t.type_name()).filter(|d| d != "UNKNOWN TYPE"),
            role: t.info.role.code().into(),
            country: t.country.map(str::to_string),
            notable: t.notable.map(str::to_string),
            emergency: t.emergency(),
            first: now,
            last: now,
            min_nm: range,
            min_brg: brg,
            min_alt: t.alt_ft(),
            max_alt: t.alt_ft(),
        }
    }

    fn observe(&mut self, t: &Track, range: f64, brg: f64, now: f64) {
        self.last = now;
        let ident = t.c.ident();
        // A callsign beats a bare hex once the feed has one.
        if ident != t.c.hex.to_uppercase() {
            self.ident = ident;
        }
        if self.typ.is_none() && !t.is_sea() {
            self.typ = t.c.icao_type.clone();
        }
        if self.notable.is_none() {
            self.notable = t.notable.map(str::to_string);
        }
        if let Some(e) = t.emergency() {
            self.emergency = Some(e);
        }
        if range < self.min_nm {
            self.min_nm = range;
            self.min_brg = brg;
            self.min_alt = t.alt_ft();
        }
        if let Some(a) = t.alt_ft() {
            self.max_alt = Some(self.max_alt.map_or(a, |m| m.max(a)));
        }
    }

    /// Folds in another record of the same contact whose time overlaps or nearly touches this.
    fn absorb(&mut self, o: &Sighting) {
        if o.last > self.last {
            self.ident = o.ident.clone();
        }
        self.first = self.first.min(o.first);
        self.last = self.last.max(o.last);
        if o.min_nm < self.min_nm {
            self.min_nm = o.min_nm;
            self.min_brg = o.min_brg;
            self.min_alt = o.min_alt;
        }
        self.max_alt = match (self.max_alt, o.max_alt) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        for (mine, theirs) in [(&mut self.typ, &o.typ), (&mut self.desc, &o.desc), (&mut self.country, &o.country), (&mut self.notable, &o.notable), (&mut self.emergency, &o.emergency)] {
            if mine.is_none() {
                *mine = theirs.clone();
            }
        }
    }

    pub fn is_sea(&self) -> bool {
        self.kind == "sea"
    }
}

/// "air", "sea" or "uas" (a civil drone).
pub fn kind_of(t: &Track) -> &'static str {
    if t.is_sea() {
        "sea"
    } else if t.is_drone() {
        "uas"
    } else {
        "air"
    }
}

/// The recorded trails that end after `since`, from the file.
pub fn trails_since(since: f64) -> Vec<Trail> {
    let mut v = read_trails_file();
    v.retain(|t| t.end() >= since);
    v
}

fn state_dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("PICKET_STATE_DIR") {
        return Some(PathBuf::from(d));
    }
    if let Some(d) = std::env::var_os("PICKET_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    dirs::state_dir().or_else(dirs::data_local_dir).map(|d| d.join("picket"))
}

pub fn path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("sightings.jsonl"))
}

/// Where the tracks flown near home are kept, for the replay.
pub fn trails_path() -> Option<PathBuf> {
    state_dir().map(|d| d.join("trails.jsonl"))
}

/// Trails are kept a week; the replay looks back a day.
pub const TRAIL_KEEP_DAYS: f64 = 7.0;
/// A breadcrumb at most this often.
pub const TRAIL_STEP_S: f64 = 20.0;

/// The path a contact flew while it was near home: [unix seconds, lat, lon, altitude ft].
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Trail {
    pub id: String,
    pub kind: String,
    pub ident: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub typ: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desc: Option<String>,
    pub role: String,
    pub pts: Vec<(f64, f64, f64, Option<i32>)>,
}

impl Trail {
    pub fn is_sea(&self) -> bool {
        self.kind == "sea"
    }
    pub fn start(&self) -> f64 {
        self.pts.first().map(|p| p.0).unwrap_or(0.0)
    }
    pub fn end(&self) -> f64 {
        self.pts.last().map(|p| p.0).unwrap_or(0.0)
    }

    /// Where it was at `t`, interpolated, with ground speed (kt), track and altitude. None
    /// before it showed up or once it's been gone a minute.
    pub fn at(&self, t: f64) -> Option<(LatLon, f64, f64, Option<i32>)> {
        let (first, last) = (self.pts.first()?, self.pts.last()?);
        if t < first.0 || t > last.0 + 60.0 {
            return None;
        }
        // The segment holding `t`; past the last crumb, the last segment (held at its end).
        let i = self.pts.partition_point(|p| p.0 <= t).saturating_sub(1).min(self.pts.len().saturating_sub(2));
        let a = self.pts[i];
        let b = *self.pts.get(i + 1).unwrap_or(&a);
        let span = b.0 - a.0;
        let k = if span > 0.0 { ((t - a.0) / span).clamp(0.0, 1.0) } else { 0.0 };
        let pa = LatLon::new(a.1, a.2);
        let pb = LatLon::new(b.1, b.2);
        let (d, brg) = crate::geo::range_bearing(pa, pb);
        let pos = if d > 0.0 { crate::geo::destination(pa, brg, d * k) } else { pa };
        let gs = if span > 0.0 { d / span * 3600.0 } else { 0.0 };
        let alt = match (a.3, b.3) {
            (Some(x), Some(y)) => Some((x as f64 + (y - x) as f64 * k) as i32),
            (x, y) => x.or(y),
        };
        Some((pos, gs, brg, alt))
    }
}

fn read_trails_file() -> Vec<Trail> {
    let Some(p) = trails_path() else { return vec![] };
    let Ok(text) = std::fs::read_to_string(&p) else { return vec![] };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Drops trails older than TRAIL_KEEP_DAYS. Run once at start-up.
pub fn compact_trails(now: f64) {
    let Some(p) = trails_path() else { return };
    let all = read_trails_file();
    let keep: Vec<&Trail> = all.iter().filter(|t| t.end() >= now - TRAIL_KEEP_DAYS * 86400.0).collect();
    if keep.len() == all.len() {
        return;
    }
    let mut body = String::new();
    for t in keep {
        if let Ok(l) = serde_json::to_string(t) {
            body.push_str(&l);
            body.push('\n');
        }
    }
    let tmp = p.with_extension("jsonl.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

/// Merges records of the same contact that overlap in time (the scope and `picket watch` may
/// both have been logging), newest first.
pub fn merge(mut v: Vec<Sighting>) -> Vec<Sighting> {
    v.sort_by(|a, b| a.id.cmp(&b.id).then(a.first.total_cmp(&b.first)));
    let mut out: Vec<Sighting> = Vec::with_capacity(v.len());
    for s in v {
        match out.last_mut() {
            Some(l) if l.id == s.id && s.first <= l.last + GAP_S => l.absorb(&s),
            _ => out.push(s),
        }
    }
    out.sort_by(|a, b| b.last.total_cmp(&a.last));
    out
}

/// Reads the log, ignoring lines it can't parse.
pub fn read_all() -> Vec<Sighting> {
    let Some(p) = path() else { return vec![] };
    let Ok(text) = std::fs::read_to_string(&p) else { return vec![] };
    text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// Sightings since `since` (Unix seconds), merged, newest first.
pub fn recent(since: f64) -> Vec<Sighting> {
    merge(read_all().into_iter().filter(|s| s.last >= since).collect())
}

/// Drops what's older than KEEP_DAYS and merges duplicates. Run once at start-up.
pub fn compact(now: f64) {
    let Some(p) = path() else { return };
    let all = read_all();
    let keep = merge(all.iter().filter(|s| s.last >= now - KEEP_DAYS * 86400.0).cloned().collect());
    if keep.len() == all.len() {
        return;
    }
    let mut body = String::new();
    for s in keep.iter().rev() {
        if let Ok(l) = serde_json::to_string(s) {
            body.push_str(&l);
            body.push('\n');
        }
    }
    let tmp = p.with_extension("jsonl.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn append<T: Serialize>(done: &[T], p: Option<PathBuf>) {
    if done.is_empty() {
        return;
    }
    let Some(p) = p else { return };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let mut body = String::new();
    for s in done {
        if let Ok(l) = serde_json::to_string(s) {
            body.push_str(&l);
            body.push('\n');
        }
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    if let Ok(mut f) = opts.open(&p) {
        let _ = f.write_all(body.as_bytes());
    }
}

/// The sightings in progress, written out as each one ends.
pub struct Recorder {
    pub open: HashMap<String, Sighting>,
    pub radius_nm: f64,
    /// Off in the demo and in tests.
    pub write: bool,
    /// Whether the history view reads the file (on whenever writing is).
    pub read: bool,
    /// Finished this run, newest last (also in the file).
    pub closed: Vec<Sighting>,
    /// The paths flown by the open sightings, and the finished ones from this run.
    pub trails: HashMap<String, Trail>,
    pub trails_closed: Vec<Trail>,
}

impl Recorder {
    pub fn new(radius_nm: f64, write: bool) -> Recorder {
        Recorder { open: HashMap::new(), radius_nm, write, read: write, closed: vec![], trails: HashMap::new(), trails_closed: vec![] }
    }

    /// Notes where `t` is now. Returns true if this starts a new sighting.
    pub fn observe(&mut self, t: &Track, home: LatLon, pos: LatLon, now: f64) -> bool {
        if self.radius_nm <= 0.0 {
            return false;
        }
        let (range, brg) = crate::geo::range_bearing(home, pos);
        if range > self.radius_nm {
            return false;
        }
        let key = t.c.hex.clone();
        let tr = self.trails.entry(key.clone()).or_insert_with(|| Trail {
            id: t.c.hex.clone(),
            kind: kind_of(t).into(),
            ident: t.c.short_ident(),
            typ: if t.is_sea() { None } else { t.c.icao_type.clone() },
            desc: t.c.desc.clone(),
            role: t.info.role.code().into(),
            pts: vec![],
        });
        if tr.pts.last().is_none_or(|p| now - p.0 >= TRAIL_STEP_S) {
            let r4 = |v: f64| (v * 1e4).round() / 1e4;
            tr.pts.push((now.round(), r4(pos.lat), r4(pos.lon), t.alt_ft()));
            tr.ident = t.c.short_ident();
        }
        match self.open.get_mut(&key) {
            Some(s) => {
                s.observe(t, range, brg, now);
                false
            }
            None => {
                self.open.insert(key, Sighting::from_track(t, range, brg, now));
                true
            }
        }
    }

    /// Ends sightings that have gone quiet. Returns them.
    pub fn tick(&mut self, now: f64) -> Vec<Sighting> {
        let keys: Vec<String> = self.open.iter().filter(|(_, s)| now - s.last > GAP_S).map(|(k, _)| k.clone()).collect();
        let done: Vec<Sighting> = keys.iter().filter_map(|k| self.open.remove(k)).collect();
        let trails: Vec<Trail> = keys.iter().filter_map(|k| self.trails.remove(k)).collect();
        self.finish_trails(trails);
        self.finish(done)
    }

    /// Ends every open sighting (on quit, or when home moves).
    pub fn close_all(&mut self) -> Vec<Sighting> {
        let done: Vec<Sighting> = self.open.drain().map(|(_, s)| s).collect();
        let trails: Vec<Trail> = self.trails.drain().map(|(_, t)| t).collect();
        self.finish_trails(trails);
        self.finish(done)
    }

    fn finish_trails(&mut self, done: Vec<Trail>) {
        let done: Vec<Trail> = done.into_iter().filter(|t| t.pts.len() >= 2).collect();
        if self.write {
            append(&done, trails_path());
        }
        self.trails_closed.extend(done);
        let excess = self.trails_closed.len().saturating_sub(300);
        self.trails_closed.drain(..excess);
    }

    /// The trails for the replay: from the file (or this run) plus those still being flown.
    pub fn trails_since(&self, since: f64) -> Vec<Trail> {
        let mut v: Vec<Trail> = if self.read { read_trails_file() } else { self.trails_closed.clone() };
        v.extend(self.trails.values().filter(|t| !t.pts.is_empty()).cloned());
        v.retain(|t| t.end() >= since);
        v
    }

    fn finish(&mut self, mut done: Vec<Sighting>) -> Vec<Sighting> {
        done.sort_by(|a, b| a.last.total_cmp(&b.last));
        if self.write {
            append(&done, path());
        }
        self.closed.extend(done.iter().cloned());
        let excess = self.closed.len().saturating_sub(500);
        self.closed.drain(..excess);
        done
    }

    /// What the history view shows: the file since `since` plus what's open now, newest first.
    pub fn history(&self, since: f64) -> Vec<Sighting> {
        let mut v: Vec<Sighting> = if self.read { read_all() } else { self.closed.clone() };
        v.retain(|s| s.last >= since);
        v.extend(self.open.values().cloned());
        merge(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, first: f64, last: f64, min: f64) -> Sighting {
        Sighting {
            id: id.into(),
            kind: "air".into(),
            ident: id.to_uppercase(),
            typ: None,
            desc: None,
            role: "MIL".into(),
            country: None,
            notable: None,
            emergency: None,
            first,
            last,
            min_nm: min,
            min_brg: 0.0,
            min_alt: None,
            max_alt: Some(1000),
        }
    }

    #[test]
    fn overlapping_records_merge_and_separate_visits_dont() {
        let mut b = s("ae0001", 500.0, 900.0, 12.0);
        b.typ = Some("C17".into());
        let v = merge(vec![s("ae0001", 0.0, 600.0, 30.0), b, s("ae0001", 5000.0, 5100.0, 50.0), s("ae0002", 0.0, 10.0, 5.0)]);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].first, 5000.0, "newest first");
        let m = v.iter().find(|x| x.id == "ae0001" && x.first == 0.0).expect("merged visit");
        assert_eq!((m.last, m.min_nm, m.typ.as_deref()), (900.0, 12.0, Some("C17")));
    }

    #[test]
    fn trails_interpolate_between_breadcrumbs() {
        let t = Trail { id: "x".into(), kind: "air".into(), ident: "X".into(), typ: None, desc: None, role: "MIL".into(), pts: vec![(0.0, 0.0, 0.0, Some(1000)), (60.0, 0.0, 0.1, Some(2000))] };
        let (p, gs, trk, alt) = t.at(30.0).unwrap();
        assert!((p.lon - 0.05).abs() < 1e-3 && p.lat.abs() < 1e-6, "{p:?}");
        assert!((gs - 360.0).abs() < 5.0, "6 NM a minute is 360 kt: {gs}");
        assert!((trk - 90.0).abs() < 0.5);
        assert_eq!(alt, Some(1500));
        assert!(t.at(-1.0).is_none());
        let (p, gs, _, _) = t.at(100.0).expect("held a minute after the last crumb");
        assert!((p.lon - 0.1).abs() < 1e-3 && gs > 300.0, "held at the end, still moving: {p:?} {gs}");
        assert!(t.at(121.0).is_none());
    }

    #[test]
    fn records_round_trip_through_json() {
        let a = s("ae0001", 1.0, 2.0, 3.0);
        let line = serde_json::to_string(&a).unwrap();
        assert!(!line.contains("lat") && !line.contains("lon"), "no positions in the log: {line}");
        assert_eq!(serde_json::from_str::<Sighting>(&line).unwrap(), a);
    }
}
