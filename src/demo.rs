//! `picket demo`: invented traffic flying invented patterns around your position, for trying the
//! scope when the sky is quiet. Nothing here is a real aircraft.

use crate::feed::{Altitude, Contact, Domain, DroneInfo, FeedId, Gnss, ShipInfo, Snapshot, Source};
use crate::geo::{self, LatLon, Projection};
use crate::milinfo::Role;

#[derive(Clone, Copy)]
enum Path {
    /// Ellipse around a point given as (bearing, distance) from home; semi-axes in NM, rotation.
    Orbit { brg: f64, dist: f64, a: f64, b: f64, rot: f64, phase: f64, ccw: bool },
    /// Straight run from (bearing, distance) along `heading` for `len` NM, then round again.
    Transit { brg: f64, dist: f64, heading: f64, len: f64, offset: f64 },
}

struct Sim {
    hex: &'static str,
    call: &'static str,
    typ: &'static str,
    desc: &'static str,
    cat: &'static str,
    reg: &'static str,
    gs: f64,
    alt: i32,
    alt_wobble: i32,
    path: Path,
}

const FLEET: &[Sim] = &[
    Sim { hex: "ae5a01", call: "SHELL71", typ: "K35R", desc: "Boeing KC-135R Stratotanker", cat: "A5", reg: "62-3500", gs: 420.0, alt: 26000, alt_wobble: 0, path: Path::Orbit { brg: 45.0, dist: 55.0, a: 22.0, b: 7.0, rot: 60.0, phase: 0.0, ccw: false } },
    Sim { hex: "ae5a02", call: "VIPER11", typ: "F16", desc: "General Dynamics F-16 Fighting Falcon", cat: "A6", reg: "88-0412", gs: 470.0, alt: 19000, alt_wobble: 0, path: Path::Orbit { brg: 300.0, dist: 42.0, a: 8.0, b: 8.0, rot: 0.0, phase: 0.0, ccw: true } },
    Sim { hex: "ae5a03", call: "VIPER12", typ: "F16", desc: "General Dynamics F-16 Fighting Falcon", cat: "A6", reg: "88-0417", gs: 470.0, alt: 19500, alt_wobble: 0, path: Path::Orbit { brg: 300.0, dist: 42.0, a: 8.0, b: 8.0, rot: 0.0, phase: 6.0, ccw: true } },
    Sim { hex: "ae5a0c", call: "HAWG31", typ: "A10", desc: "Fairchild A-10C Thunderbolt II", cat: "A6", reg: "79-0098", gs: 420.0, alt: 25500, alt_wobble: 0, path: Path::Orbit { brg: 45.0, dist: 55.0, a: 22.0, b: 7.0, rot: 60.0, phase: -1.0, ccw: false } },
    Sim { hex: "ae5a04", call: "RCH452", typ: "C17", desc: "Boeing C-17A Globemaster III", cat: "A5", reg: "05-5140", gs: 445.0, alt: 33000, alt_wobble: 0, path: Path::Transit { brg: 225.0, dist: 140.0, heading: 40.0, len: 280.0, offset: 0.35 } },
    Sim { hex: "ae5a05", call: "DUSTOFF2", typ: "H60", desc: "Sikorsky UH-60M Black Hawk", cat: "A7", reg: "13-20612", gs: 115.0, alt: 1500, alt_wobble: 300, path: Path::Orbit { brg: 160.0, dist: 7.0, a: 4.0, b: 2.5, rot: 20.0, phase: 0.0, ccw: false } },
    Sim { hex: "ae5a06", call: "PELICAN5", typ: "P8", desc: "Boeing P-8A Poseidon", cat: "A5", reg: "169329", gs: 300.0, alt: 24000, alt_wobble: 0, path: Path::Orbit { brg: 135.0, dist: 88.0, a: 30.0, b: 12.0, rot: 100.0, phase: 120.0, ccw: false } },
    Sim { hex: "4d03c1", call: "NATO06", typ: "E3TF", desc: "Boeing E-3A Sentry", cat: "A5", reg: "LX-N90443", gs: 360.0, alt: 30000, alt_wobble: 0, path: Path::Orbit { brg: 330.0, dist: 95.0, a: 16.0, b: 16.0, rot: 0.0, phase: 200.0, ccw: false } },
    Sim { hex: "ae5a08", call: "HERKY73", typ: "C30J", desc: "Lockheed Martin C-130J Super Hercules", cat: "A4", reg: "08-5683", gs: 290.0, alt: 22000, alt_wobble: 0, path: Path::Transit { brg: 90.0, dist: 120.0, heading: 268.0, len: 240.0, offset: 0.6 } },
    Sim { hex: "ae5a09", call: "TALON21", typ: "T38", desc: "Northrop T-38C Talon", cat: "A2", reg: "65-10421", gs: 380.0, alt: 12000, alt_wobble: 1500, path: Path::Orbit { brg: 20.0, dist: 26.0, a: 5.0, b: 5.0, rot: 0.0, phase: 90.0, ccw: false } },
    Sim { hex: "ae5a0a", call: "BRAWL41", typ: "Q9", desc: "General Atomics MQ-9 Reaper", cat: "B6", reg: "17-4310", gs: 170.0, alt: 16000, alt_wobble: 0, path: Path::Orbit { brg: 250.0, dist: 30.0, a: 3.5, b: 3.5, rot: 0.0, phase: 0.0, ccw: true } },
    Sim { hex: "ae5a0b", call: "TABOO12", typ: "B52", desc: "Boeing B-52H Stratofortress", cat: "A5", reg: "61-0012", gs: 430.0, alt: 35000, alt_wobble: 0, path: Path::Transit { brg: 0.0, dist: 170.0, heading: 172.0, len: 340.0, offset: 0.15 } },
];

struct SimShip {
    mmsi: &'static str,
    name: &'static str,
    call: &'static str,
    role: Role,
    service: Option<&'static str>,
    ship_type: u8,
    len: u16,
    kt: f64,
    nav: u8,
    dest: &'static str,
    path: Path,
}

/// Invented ships (invented names too), steaming invented courses.
const FLOTILLA: &[SimShip] = &[
    SimShip { mmsi: "369990001", name: "USS KESTREL", call: "NKST", role: Role::Warship, service: Some("US NAVY"), ship_type: 35, len: 155, kt: 18.0, nav: 0, dest: "", path: Path::Transit { brg: 200.0, dist: 60.0, heading: 25.0, len: 140.0, offset: 0.3 } },
    SimShip { mmsi: "366990002", name: "USCGC SENTRY", call: "NSEN", role: Role::CoastGuard, service: Some("US COAST GUARD"), ship_type: 55, len: 127, kt: 11.0, nav: 0, dest: "PATROL", path: Path::Orbit { brg: 120.0, dist: 22.0, a: 9.0, b: 4.0, rot: 40.0, phase: 0.0, ccw: false } },
    SimShip { mmsi: "369990003", name: "USNS RANGELY", call: "NRNG", role: Role::Auxiliary, service: Some("MILITARY SEALIFT COMMAND"), ship_type: 70, len: 206, kt: 0.0, nav: 1, dest: "ANCHORAGE B", path: Path::Orbit { brg: 75.0, dist: 35.0, a: 0.01, b: 0.01, rot: 0.0, phase: 0.0, ccw: false } },
];

/// (east, north) NM from home at time t.
fn place(p: Path, gs: f64, t: f64) -> (f64, f64) {
    match p {
        Path::Orbit { brg, dist, a, b, rot, phase, ccw } => {
            let (cs, cc) = brg.to_radians().sin_cos();
            let (ce, cn) = (dist * cs, dist * cc);
            let circumference = std::f64::consts::TAU * ((a * a + b * b) / 2.0).sqrt();
            let theta = phase.to_radians() + (gs * t / 3600.0) / circumference * std::f64::consts::TAU * if ccw { -1.0 } else { 1.0 };
            let (x, y) = (a * theta.sin(), b * theta.cos());
            let (rs, rc) = rot.to_radians().sin_cos();
            (ce + x * rc + y * rs, cn - x * rs + y * rc)
        }
        Path::Transit { brg, dist, heading, len, offset } => {
            let (bs, bc) = brg.to_radians().sin_cos();
            let along = ((gs * t / 3600.0) / len + offset).rem_euclid(1.0) * len;
            let (hs, hc) = heading.to_radians().sin_cos();
            (dist * bs + along * hs, dist * bc + along * hc)
        }
    }
}

pub fn snapshot(home: LatLon, t: f64) -> Snapshot {
    let proj = Projection::new(home);
    let mut contacts = Vec::with_capacity(FLEET.len());
    for (i, s) in FLEET.iter().enumerate() {
        let lag = 0.4 + (i % 3) as f64 * 0.7;
        let pt = t - lag;
        let (e, n) = place(s.path, s.gs, pt);
        let (e2, n2) = place(s.path, s.gs, pt + 2.0);
        let pos = proj.inverse(e, n);
        let ahead = proj.inverse(e2, n2);
        let (_, track) = geo::range_bearing(pos, ahead);
        let wobble = (s.alt_wobble as f64 * (pt / 47.0 + i as f64).sin()) as i32;
        let vrate = (s.alt_wobble as f64 * (pt / 47.0 + i as f64).cos() / 47.0 * 60.0) as i32;
        let mut c = Contact::blank(s.hex);
        c.callsign = Some(s.call.into());
        c.reg = Some(s.reg.into());
        c.icao_type = Some(s.typ.into());
        c.desc = Some(s.desc.into());
        c.category = Some(s.cat.into());
        c.alt = Some(Altitude::Feet(s.alt + wobble));
        c.vrate = Some(vrate);
        c.gs = Some(s.gs);
        c.track = Some(track);
        c.pos = Some(pos);
        c.pos_time = pt;
        c.seen_time = t - 0.2;
        c.source = Source::Adsb;
        // One of them declares an emergency for a while every five minutes.
        let emergency = s.call == "TALON21" && (120.0..165.0).contains(&t.rem_euclid(300.0));
        c.squawk = Some(if emergency { "7700".into() } else { format!("{:04}", 4000 + i * 11) });
        // One flies through some GPS jamming.
        if s.call == "HERKY73" {
            c.gnss = Some(Gnss { nic: Some(2), nac_p: Some(4), lost_ago: Some(40.0) });
        }
        c.feeds = FeedId::AdsbFi.bit() | if i % 2 == 0 { FeedId::AdsbLol.bit() } else { FeedId::SdrAdsb.bit() };
        contacts.push(c);
    }
    for (i, s) in FLOTILLA.iter().enumerate() {
        let pt = t - 3.0 - i as f64 * 2.0;
        let (e, n) = place(s.path, s.kt, pt);
        let (e2, n2) = place(s.path, s.kt.max(0.1), pt + 60.0);
        let pos = proj.inverse(e, n);
        let (_, course) = geo::range_bearing(pos, proj.inverse(e2, n2));
        let mut c = Contact::blank(s.mmsi);
        c.domain = Domain::Sea;
        c.callsign = Some(s.name.into());
        c.reg = Some(s.call.into());
        c.desc = Some(format!("{} (AIS TYPE {})", crate::naval::type_text(s.ship_type), s.ship_type));
        c.operator = s.service.map(String::from);
        c.gs = Some(s.kt);
        c.track = (s.kt > 0.0).then_some(course);
        c.pos = Some(pos);
        c.pos_time = pt;
        c.seen_time = pt;
        c.source = Source::Ais;
        c.ship = Some(ShipInfo {
            mmsi: s.mmsi.parse().expect("demo MMSI"),
            role: s.role,
            ship_type: Some(s.ship_type),
            imo: None,
            dest: (!s.dest.is_empty()).then(|| s.dest.to_string()),
            nav_status: Some(s.nav),
            length_m: Some(s.len),
            beam_m: Some(s.len / 8),
            heading: (s.kt > 0.0).then_some(course.round()),
        });
        contacts.push(c);
    }
    contacts.push(drone(&proj, t));
    Snapshot { contacts, statuses: vec![], at: t, covers: &[Domain::Air, Domain::Sea, Domain::Drone] }
}

/// An invented quadcopter circling a field a mile and a half out, its operator standing nearby.
fn drone(proj: &Projection, t: f64) -> Contact {
    let path = Path::Orbit { brg: 300.0, dist: 1.5, a: 0.12, b: 0.08, rot: 30.0, phase: 0.0, ccw: false };
    let (e, n) = place(path, 25.0, t);
    let (e2, n2) = place(path, 25.0, t + 2.0);
    let pos = proj.inverse(e, n);
    let (_, track) = geo::range_bearing(pos, proj.inverse(e2, n2));
    let op = proj.inverse(1.5 * 300f64.to_radians().sin() + 0.25, 1.5 * 300f64.to_radians().cos() - 0.1);
    let height = 95.0 + 30.0 * (t / 40.0).sin();
    let mut c = Contact::blank("uas-demo-quad");
    c.domain = Domain::Drone;
    c.callsign = Some("1581F5DEMO00042".into());
    c.reg = Some("DEMO-OP-0042".into());
    c.desc = Some(crate::odid::ua_type_text(2).into());
    c.category = Some("B6".into());
    c.alt = Some(Altitude::Feet(((1900.0 + height) * 3.28084) as i32));
    c.gs = Some(25.0);
    c.track = Some(track);
    c.vrate = Some((30.0 / 40.0 * (t / 40.0).cos() * 196.85) as i32);
    c.pos = Some(pos);
    c.pos_time = t - 0.5;
    c.seen_time = t - 0.5;
    c.source = Source::RemoteId;
    c.feeds = FeedId::RemoteId.bit();
    c.drone = Some(DroneInfo {
        id: "1581F5DEMO00042".into(),
        id_type: 1,
        ua_type: 2,
        status: 2,
        height_m: Some(height),
        height_agl: true,
        op_pos: Some(op),
        op_kind: 1,
        operator_id: Some("DEMO-OP-0042".into()),
        self_id: Some("DEMO FLIGHT".into()),
        eu_class: None,
        mac: Some("02:00:00:de:00:42".into()),
        rssi: Some(-72),
        via: "BLE".into(),
    });
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_traffic_flies_at_its_stated_speed() {
        let home = LatLon::new(39.0, -104.7);
        let a = snapshot(home, 10_000.0);
        let b = snapshot(home, 10_010.0);
        for (x, y) in a.contacts.iter().zip(&b.contacts) {
            let (d, _) = geo::range_bearing(x.pos.unwrap(), y.pos.unwrap());
            let kt = d / 10.0 * 3600.0;
            let want = x.gs.unwrap();
            // Ellipses speed up and slow down; transits can wrap round.
            assert!(kt < want * 1.6 + 0.5, "{} went {kt:.0} kt, expected about {want}", x.hex);
        }
        assert!(a.contacts.iter().all(|c| c.pos.unwrap().is_valid()));
        assert_eq!(a.contacts.iter().filter(|c| c.is_drone()).count(), 1);
        let ships: Vec<_> = a.contacts.iter().filter(|c| c.is_sea()).collect();
        assert_eq!(ships.len(), FLOTILLA.len());
        assert!(ships.iter().all(|c| c.ship.is_some() && c.alt.is_none()));
    }

    #[test]
    fn the_demo_emergency_comes_and_goes() {
        let home = LatLon::new(0.0, 0.0);
        let sq = |t: f64| snapshot(home, t).contacts.iter().find(|c| c.callsign.as_deref() == Some("TALON21")).unwrap().squawk.clone().unwrap();
        assert_eq!(sq(130.0), "7700");
        assert_ne!(sq(200.0), "7700");
    }
}
