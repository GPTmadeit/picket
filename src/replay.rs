//! Replay: the last day's tracks near home flown again on the scope, sped up. The live picture
//! is put aside while it runs and comes back, caught up, when it ends.

use crate::feed::{Altitude, Contact, Domain, ShipInfo, Snapshot, Source};
use crate::milinfo::Role;
use crate::sightings::Trail;
use crate::tracks::Tracks;

pub const SPEEDS: [f64; 6] = [60.0, 300.0, 600.0, 1800.0, 3600.0, 7200.0];
/// How far back the replay starts.
pub const WINDOW_S: f64 = 86400.0;

pub struct Replay {
    pub trails: Vec<Trail>,
    pub start: f64,
    pub end: f64,
    /// Replay time (Unix seconds).
    pub t: f64,
    pub speed: f64,
    pub playing: bool,
    /// Set after a jump backwards: the tracks start over.
    pub reset: bool,
    /// The live picture, put aside.
    pub live: Tracks,
    pub live_log: std::collections::VecDeque<crate::app::LogLine>,
    pub live_ghosts: Vec<crate::app::Ghost>,
    /// Feed snapshots that came in meanwhile, newest per kind.
    pub pending: Vec<Snapshot>,
    /// Sightings over the window, as (start, end), for the timeline's density marks.
    pub spans: Vec<(f64, f64)>,
}

impl Replay {
    pub fn seek(&mut self, dt: f64) {
        let t = (self.t + dt).clamp(self.start, self.end);
        if t < self.t {
            self.reset = true;
        }
        self.t = t;
    }

    pub fn faster(&mut self, up: bool) {
        let i = SPEEDS.iter().position(|s| *s >= self.speed).unwrap_or(2);
        let j = if up { (i + 1).min(SPEEDS.len() - 1) } else { i.saturating_sub(1) };
        self.speed = SPEEDS[j];
    }

    /// Keeps only the newest snapshot of each kind of traffic.
    pub fn hold(&mut self, s: Snapshot) {
        self.pending.retain(|p| p.covers != s.covers);
        self.pending.push(s);
    }

    /// How busy each of `n` slices of the window was, for the timeline.
    pub fn density(&self, n: usize) -> Vec<usize> {
        let mut v = vec![0; n];
        let span = (self.end - self.start).max(1.0);
        for (a, b) in &self.spans {
            let i0 = (((a - self.start) / span) * n as f64).floor().max(0.0) as usize;
            let i1 = (((b - self.start) / span) * n as f64).floor().max(0.0) as usize;
            for x in v.iter_mut().take(i1.min(n - 1) + 1).skip(i0.min(n - 1)) {
                *x += 1;
            }
        }
        v
    }
}

fn role_of(code: &str) -> Role {
    Role::ALL.into_iter().find(|r| r.code() == code).unwrap_or(Role::Unknown)
}

/// Every recorded contact where it was at `t`, as a feed would have reported it.
pub fn snapshot_at(trails: &[Trail], t: f64) -> Snapshot {
    let mut contacts = vec![];
    for tr in trails {
        let Some((pos, gs, trk, alt)) = tr.at(t) else { continue };
        let mut c = Contact::blank(&tr.id);
        c.callsign = Some(tr.ident.clone());
        c.icao_type = tr.typ.clone();
        c.desc = tr.desc.clone();
        c.pos = Some(pos);
        c.pos_time = t;
        c.seen_time = t;
        c.gs = Some(gs);
        c.track = (gs > 1.0).then_some(trk);
        if tr.is_sea() {
            c.domain = Domain::Sea;
            c.source = Source::Ais;
            c.ship = Some(ShipInfo {
                mmsi: tr.id.parse().unwrap_or(0),
                role: role_of(&tr.role),
                ship_type: None,
                imo: None,
                dest: None,
                nav_status: None,
                length_m: None,
                beam_m: None,
                heading: None,
            });
        } else {
            c.source = Source::Adsb;
            c.alt = alt.map(|a| if a <= 0 { Altitude::Ground } else { Altitude::Feet(a) });
        }
        contacts.push(c);
    }
    Snapshot { contacts, statuses: vec![], at: t, covers: &[Domain::Air, Domain::Sea] }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trail(id: &str, t0: f64) -> Trail {
        Trail { id: id.into(), kind: "air".into(), ident: id.to_uppercase(), typ: Some("C17".into()), desc: None, role: "TPT".into(), pts: vec![(t0, 40.0, -100.0, Some(30000)), (t0 + 60.0, 40.0, -99.9, Some(30000))] }
    }

    #[test]
    fn only_what_was_there_then_shows() {
        let tr = vec![trail("a", 0.0), trail("b", 1000.0)];
        let s = snapshot_at(&tr, 30.0);
        assert_eq!(s.contacts.len(), 1);
        assert_eq!(s.contacts[0].callsign.as_deref(), Some("A"));
        assert_eq!(snapshot_at(&tr, 1030.0).contacts[0].hex, "b");
    }

    #[test]
    fn speed_steps_and_seek_limits() {
        let mut r = Replay { trails: vec![], start: 0.0, end: 100.0, t: 50.0, speed: 600.0, playing: true, reset: false, live: Tracks::default(), live_log: Default::default(), live_ghosts: vec![], pending: vec![], spans: vec![(10.0, 20.0)] };
        r.faster(true);
        assert_eq!(r.speed, 1800.0);
        r.faster(false);
        r.faster(false);
        assert_eq!(r.speed, 300.0);
        r.seek(-500.0);
        assert_eq!((r.t, r.reset), (0.0, true));
        r.seek(500.0);
        assert_eq!(r.t, 100.0);
        let d = r.density(10);
        assert_eq!(d[1] + d[2], 2);
    }
}
