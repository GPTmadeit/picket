//! Military ships, from AIS. Two sources:
//!
//! - **aisstream.io**: a free live feed of AIS from around the world, over a WebSocket, with a
//!   free key. It has to be told which area to send, so it gets a box snapped out to whole
//!   10-degree squares around what the scope is showing (never your position), or the world.
//! - **Digitraffic**: Finland's open AIS feed for the northern Baltic, no key. It's one list for
//!   its whole area, fetched only while the scope is looking at the Baltic.
//!
//! Every ship heard is remembered for a while, so that a ship whose type arrives in one message
//! and position in another is still recognised; the military ones go to the scope every two
//! seconds.

use crate::feed::{Contact, Domain, FeedId, FeedStatus, ShipInfo, Snapshot, Source};
use crate::geo::{GeoBox, LatLon};
use crate::naval::{self, Naval};
use crate::ws;
use anyhow::{Context, Result};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the scope tells the ship thread.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wanted {
    pub key: Option<String>,
    /// Centre and reach (NM) of what's on screen.
    pub view: Option<(LatLon, f64)>,
    /// Ask aisstream for the whole world instead of the area being viewed.
    pub world: bool,
}

pub type Shared = Arc<Mutex<Wanted>>;

const SNAPSHOT_EVERY: Duration = Duration::from_secs(2);
/// Military ships not heard from in this long are forgotten...
pub const KEEP_MIL_S: f64 = 1800.0;
/// ...and everything else after this (kept only for its name and type).
const KEEP_OTHER_S: f64 = 900.0;
const MAX_SHIPS: usize = 250_000;
const BOX_STEP: f64 = 10.0;
/// Digitraffic's coverage: the northern Baltic, Gulf of Finland and Gulf of Bothnia.
const BALTIC: (f64, f64, f64, f64) = (53.5, 66.5, 9.0, 32.0);
/// Status texts the scope treats specially.
pub const NO_KEY: &str = "NO KEY";
pub const CONNECTING: &str = "CONNECTING";
const AIS_TYPES: [&str; 5] = ["PositionReport", "StandardClassBPositionReport", "ExtendedClassBPositionReport", "ShipStaticData", "StaticDataReport"];

pub fn aisstream_url() -> String {
    std::env::var("PICKET_AIS_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| FeedId::AisStream.url().to_string())
}

fn digitraffic_url() -> String {
    std::env::var("PICKET_DIGITRAFFIC_URL").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| FeedId::Digitraffic.url().to_string())
}

#[derive(Clone, Debug, Default)]
pub struct Ship {
    pub mmsi: u32,
    pub name: Option<String>,
    pub ship_type: Option<u8>,
    pub call: Option<String>,
    pub imo: Option<u32>,
    pub dest: Option<String>,
    pub nav: Option<u8>,
    pub len_m: Option<u16>,
    pub beam_m: Option<u16>,
    pub pos: Option<LatLon>,
    pub pos_time: f64,
    pub seen: f64,
    pub sog: Option<f64>,
    pub cog: Option<f64>,
    pub hdg: Option<f64>,
    pub feeds: u8,
    /// Whether it's military, worked out again whenever the name or type changes.
    pub mil: Option<Naval>,
}

impl Ship {
    fn refresh(&mut self) {
        self.mil = naval::classify(self.name.as_deref(), self.ship_type, self.mmsi);
    }

    fn contact(&self, nav: Naval) -> Contact {
        let mut c = Contact::blank(&self.mmsi.to_string());
        c.domain = Domain::Sea;
        c.callsign = self.name.clone();
        c.reg = self.call.clone();
        c.desc = self.ship_type.map(|t| format!("{} (AIS TYPE {t})", naval::type_text(t)));
        c.operator = nav.service.map(String::from);
        c.gs = self.sog;
        c.track = self.cog.or(self.hdg);
        c.pos = self.pos;
        c.pos_time = self.pos_time;
        c.seen_time = self.seen;
        c.source = Source::Ais;
        c.feeds = self.feeds;
        c.emergency = (self.nav == Some(14)).then(|| "AIS-SART".to_string());
        c.ship = Some(ShipInfo {
            mmsi: self.mmsi,
            role: nav.role,
            ship_type: self.ship_type,
            imo: self.imo,
            dest: self.dest.clone(),
            nav_status: self.nav,
            length_m: self.len_m,
            beam_m: self.beam_m,
            heading: self.hdg,
        });
        c
    }

    fn set_dims(&mut self, d: Option<&Value>) {
        let Some(d) = d else { return };
        let g = |k: &str| d.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let (len, beam) = (g("A") + g("B"), g("C") + g("D"));
        if len > 0.0 && len < 600.0 {
            self.len_m = Some(len as u16);
        }
        if beam > 0.0 && beam < 100.0 {
            self.beam_m = Some(beam as u16);
        }
    }

    fn set_type(&mut self, t: Option<f64>) {
        if let Some(t) = t.filter(|t| (1.0..100.0).contains(t)) {
            self.ship_type = Some(t as u8);
        }
    }
}

/// Every ship heard recently, by MMSI.
#[derive(Default)]
pub struct Fleet {
    pub ships: HashMap<u32, Ship>,
}

impl Fleet {
    fn ship(&mut self, mmsi: u32, now: f64, feed: u8) -> &mut Ship {
        let s = self.ships.entry(mmsi).or_insert_with(|| Ship { mmsi, ..Default::default() });
        s.seen = s.seen.max(now);
        s.feeds |= feed;
        s
    }

    /// The military ships with somewhere to draw them.
    pub fn military(&self, now: f64) -> Vec<Contact> {
        let mut v: Vec<Contact> = self
            .ships
            .values()
            .filter(|s| s.pos.is_some() && now - s.pos_time <= KEEP_MIL_S)
            .filter_map(|s| s.mil.map(|n| s.contact(n)))
            .collect();
        v.sort_by(|a, b| a.hex.cmp(&b.hex));
        v
    }

    fn prune(&mut self, now: f64) {
        self.ships.retain(|_, s| {
            let age = now - s.seen;
            age < KEEP_OTHER_S || (age < KEEP_MIL_S && s.mil.is_some())
        });
        if self.ships.len() > MAX_SHIPS {
            let mut ages: Vec<(f64, u32)> = self.ships.values().filter(|s| s.mil.is_none()).map(|s| (s.seen, s.mmsi)).collect();
            ages.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, m) in ages.iter().take(self.ships.len() - MAX_SHIPS) {
                self.ships.remove(m);
            }
        }
    }
}

fn clean_text(s: &str) -> Option<String> {
    let t: String = s.chars().map(|c| if c == '@' || c.is_control() { ' ' } else { c }).collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

fn num(v: &Value, k: &str) -> Option<f64> {
    v.get(k)?.as_f64().filter(|x| x.is_finite())
}

fn text(v: &Value, k: &str) -> Option<String> {
    v.get(k)?.as_str().and_then(clean_text)
}

fn position(lat: Option<f64>, lon: Option<f64>) -> Option<LatLon> {
    let (lat, lon) = (lat?, lon?);
    // 91/181 is AIS for "not available", and 0/0 is a receiver with no idea.
    if lat.abs() > 90.0 || lon.abs() > 180.0 || (lat == 0.0 && lon == 0.0) {
        return None;
    }
    Some(LatLon::new(lat, lon))
}

fn speed(v: Option<f64>) -> Option<f64> {
    v.filter(|s| (0.0..102.2).contains(s))
}

fn angle(v: Option<f64>) -> Option<f64> {
    v.filter(|a| (0.0..360.0).contains(a))
}

/// Folds one aisstream message in. `Err` carries an error the server sent.
pub fn apply_aisstream(fleet: &mut Fleet, v: &Value, now: f64) -> std::result::Result<(), String> {
    if let Some(e) = v.get("error").or_else(|| v.get("Error")).and_then(Value::as_str) {
        return Err(e.to_string());
    }
    let Some(mt) = v.get("MessageType").and_then(Value::as_str) else { return Ok(()) };
    let meta = v.get("MetaData");
    let body = v.get("Message").and_then(|m| m.get(mt));
    let mmsi = meta.and_then(|m| m.get("MMSI")).and_then(Value::as_u64).or_else(|| body.and_then(|b| b.get("UserID")).and_then(Value::as_u64));
    let Some(mmsi) = mmsi.filter(|m| (1..=999_999_999).contains(m)) else { return Ok(()) };
    if !AIS_TYPES.contains(&mt) {
        return Ok(());
    }
    let meta_pos = meta.and_then(|m| position(num(m, "latitude").or_else(|| num(m, "Latitude")), num(m, "longitude").or_else(|| num(m, "Longitude"))));
    let s = fleet.ship(mmsi as u32, now, FeedId::AisStream.bit());
    if let Some(n) = meta.and_then(|m| text(m, "ShipName")) {
        s.name = Some(n);
    }
    let Some(b) = body else {
        s.refresh();
        return Ok(());
    };
    match mt {
        "PositionReport" | "StandardClassBPositionReport" | "ExtendedClassBPositionReport" => {
            if let Some(p) = position(num(b, "Latitude"), num(b, "Longitude")).or(meta_pos) {
                s.pos = Some(p);
                s.pos_time = now;
            }
            s.sog = speed(num(b, "Sog"));
            s.cog = angle(num(b, "Cog"));
            s.hdg = angle(num(b, "TrueHeading"));
            if mt == "PositionReport" {
                s.nav = num(b, "NavigationalStatus").filter(|n| (0.0..15.0).contains(n)).map(|n| n as u8);
            }
            if mt == "ExtendedClassBPositionReport" {
                if let Some(n) = text(b, "Name") {
                    s.name = Some(n);
                }
                s.set_type(num(b, "Type"));
                s.set_dims(b.get("Dimension"));
            }
        }
        "ShipStaticData" => {
            if let Some(n) = text(b, "Name") {
                s.name = Some(n);
            }
            s.set_type(num(b, "Type"));
            s.call = text(b, "CallSign").or(s.call.take());
            s.imo = num(b, "ImoNumber").filter(|i| *i >= 1_000_000.0 && *i < 10_000_000.0).map(|i| i as u32).or(s.imo);
            s.dest = text(b, "Destination").or(s.dest.take());
            s.set_dims(b.get("Dimension"));
            // A static report carries no position of its own; the feed's last known one will do
            // until a position report comes, treated as a few minutes old.
            if s.pos.is_none()
                && let Some(p) = meta_pos
            {
                s.pos = Some(p);
                s.pos_time = now - 180.0;
            }
        }
        "StaticDataReport" => {
            if let Some(a) = b.get("ReportA").filter(|a| a.get("Valid").and_then(Value::as_bool) != Some(false))
                && let Some(n) = text(a, "Name")
            {
                s.name = Some(n);
            }
            if let Some(r) = b.get("ReportB").filter(|r| r.get("Valid").and_then(Value::as_bool) != Some(false)) {
                s.set_type(num(r, "ShipType"));
                s.call = text(r, "CallSign").or(s.call.take());
                s.set_dims(r.get("Dimension"));
            }
        }
        _ => {}
    }
    s.refresh();
    Ok(())
}

/// Folds in one message from your own AIS receiver.
pub fn apply_nmea(fleet: &mut Fleet, m: &crate::nmea::AisMsg, now: f64) {
    if !(1..=999_999_999).contains(&m.mmsi) {
        return;
    }
    let s = fleet.ship(m.mmsi, now, FeedId::SdrAis.bit());
    if let (Some(la), Some(lo)) = (m.lat, m.lon)
        && let Some(p) = position(Some(la), Some(lo))
    {
        s.pos = Some(p);
        s.pos_time = now;
        s.sog = m.sog;
        s.cog = m.cog;
        s.hdg = m.hdg;
        if m.nav.is_some() {
            s.nav = m.nav;
        }
    }
    if let Some(n) = &m.name {
        s.name = Some(n.clone());
    }
    if m.ship_type.is_some() {
        s.ship_type = m.ship_type;
    }
    s.call = m.call.clone().or(s.call.take());
    s.imo = m.imo.or(s.imo);
    s.dest = m.dest.clone().or(s.dest.take());
    s.len_m = m.len_m.or(s.len_m);
    s.beam_m = m.beam_m.or(s.beam_m);
    s.refresh();
}

/// Digitraffic's vessel list: names, types and sizes.
pub fn apply_digitraffic_vessels(fleet: &mut Fleet, v: &Value, now: f64) -> usize {
    let Some(list) = v.as_array() else { return 0 };
    let bit = FeedId::Digitraffic.bit();
    let mut n = 0;
    for x in list {
        let Some(mmsi) = x.get("mmsi").and_then(Value::as_u64).filter(|m| (1..=999_999_999).contains(m)) else { continue };
        let s = fleet.ship(mmsi as u32, now, bit);
        if let Some(name) = text(x, "name") {
            s.name = Some(name);
        }
        s.set_type(num(x, "shipType"));
        s.call = text(x, "callSign").or(s.call.take());
        s.imo = num(x, "imo").filter(|i| *i >= 1_000_000.0 && *i < 10_000_000.0).map(|i| i as u32).or(s.imo);
        s.dest = text(x, "destination").or(s.dest.take());
        let g = |k: &str| num(x, k).unwrap_or(0.0);
        let (len, beam) = (g("referencePointA") + g("referencePointB"), g("referencePointC") + g("referencePointD"));
        if len > 0.0 && len < 600.0 {
            s.len_m = Some(len as u16);
        }
        if beam > 0.0 && beam < 100.0 {
            s.beam_m = Some(beam as u16);
        }
        s.refresh();
        n += 1;
    }
    n
}

/// Digitraffic's latest positions (GeoJSON).
pub fn apply_digitraffic_locations(fleet: &mut Fleet, v: &Value, now: f64) -> usize {
    let Some(list) = v.get("features").and_then(Value::as_array) else { return 0 };
    let bit = FeedId::Digitraffic.bit();
    let mut n = 0;
    for f in list {
        let Some(p) = f.get("properties") else { continue };
        let Some(mmsi) = p.get("mmsi").and_then(Value::as_u64).filter(|m| (1..=999_999_999).contains(m)) else { continue };
        let coords = f.get("geometry").and_then(|g| g.get("coordinates")).and_then(Value::as_array);
        let pos = coords.and_then(|c| position(c.get(1).and_then(Value::as_f64), c.first().and_then(Value::as_f64)));
        let Some(pos) = pos else { continue };
        let t = num(p, "timestampExternal").map(|ms| (ms / 1000.0).min(now)).unwrap_or(now);
        let s = fleet.ship(mmsi as u32, t, bit);
        if t < s.pos_time {
            continue;
        }
        s.pos = Some(pos);
        s.pos_time = t;
        s.sog = speed(num(p, "sog"));
        s.cog = angle(num(p, "cog"));
        s.hdg = angle(num(p, "heading"));
        s.nav = num(p, "navStat").filter(|n| (0.0..15.0).contains(n)).map(|n| n as u8);
        n += 1;
    }
    n
}

/// The area to ask aisstream for: what's on screen, grown to whole 10-degree squares, so it
/// says no more about where you are than which part of the map you're looking at.
pub fn coarse_boxes(view: Option<(LatLon, f64)>, world: bool) -> Option<Vec<[[f64; 2]; 2]>> {
    const ALL: [[f64; 2]; 2] = [[-90.0, -180.0], [90.0, 180.0]];
    if world {
        return Some(vec![ALL]);
    }
    let (center, reach) = view?;
    let b = GeoBox::around(center, reach * 1.1 + 30.0);
    let lo = |v: f64| (v / BOX_STEP).floor() * BOX_STEP;
    let hi = |v: f64| (v / BOX_STEP).ceil() * BOX_STEP;
    let (lat0, lat1) = (lo(b.min_lat).max(-90.0), hi(b.max_lat).min(90.0));
    let (lon0, lon1) = (lo(b.min_lon), hi(b.max_lon));
    Some(if b.all_lons || lon1 - lon0 >= 360.0 {
        vec![[[lat0, -180.0], [lat1, 180.0]]]
    } else if lon0 < -180.0 {
        vec![[[lat0, lon0 + 360.0], [lat1, 180.0]], [[lat0, -180.0], [lat1, lon1]]]
    } else if lon1 > 180.0 {
        vec![[[lat0, lon0], [lat1, 180.0]], [[lat0, -180.0], [lat1, lon1 - 360.0]]]
    } else {
        vec![[[lat0, lon0], [lat1, lon1]]]
    })
}

pub fn fmt_boxes(boxes: &[[[f64; 2]; 2]]) -> String {
    let lat = |v: f64| format!("{:.0}{}", v.abs(), if v < 0.0 { 'S' } else { 'N' });
    let lon = |v: f64| format!("{:.0}{}", v.abs(), if v < 0.0 { 'W' } else { 'E' });
    if boxes.len() == 1 && boxes[0] == [[-90.0, -180.0], [90.0, 180.0]] {
        return "WHOLE WORLD".into();
    }
    boxes.iter().map(|b| format!("{}-{} {}-{}", lat(b[0][0]), lat(b[1][0]), lon(b[0][1]), lon(b[1][1]))).collect::<Vec<_>>().join(" + ")
}

pub fn subscription(key: &str, boxes: &[[[f64; 2]; 2]]) -> String {
    serde_json::json!({ "APIKey": key, "BoundingBoxes": boxes, "FilterMessageTypes": AIS_TYPES }).to_string()
}

fn baltic_in_view(view: Option<(LatLon, f64)>) -> bool {
    let Some((c, r)) = view else { return false };
    GeoBox::around(c, r).intersects(BALTIC.0, BALTIC.1, BALTIC.2, BALTIC.3)
}

/// The aisstream connection and what's known about how it's going.
struct AisLink {
    url: String,
    ws: Option<ws::Client>,
    key: Option<String>,
    boxes: Vec<[[f64; 2]; 2]>,
    sub_at: Instant,
    connected_at: Instant,
    retry_at: Instant,
    fails: u32,
    msgs_since_connect: u64,
    window: (Instant, u64),
    rate_per_min: f64,
    error: Option<String>,
    last_ok: Option<f64>,
    /// Said "connecting" once, so the scope hears it before a slow handshake blocks.
    announced: bool,
    /// ...and a snapshot carrying that has gone out, so the handshake may start.
    announce_sent: bool,
}

impl AisLink {
    fn new() -> AisLink {
        let now = Instant::now();
        AisLink {
            url: aisstream_url(),
            ws: None,
            key: None,
            boxes: vec![],
            sub_at: now,
            connected_at: now,
            retry_at: now,
            fails: 0,
            msgs_since_connect: 0,
            window: (now, 0),
            rate_per_min: 0.0,
            error: None,
            last_ok: None,
            announced: false,
            announce_sent: false,
        }
    }

    fn drop_connection(&mut self) {
        if let Some(ws) = self.ws.take() {
            ws.close();
        }
    }

    fn fail(&mut self, why: String) {
        let instant_hangup = self.ws.is_some() && self.connected_at.elapsed() < Duration::from_secs(20) && self.msgs_since_connect == 0;
        self.drop_connection();
        self.fails = (self.fails + 1).min(8);
        // 5 s, 10 s, 20 s ... up to two minutes, with a little jitter so restarts don't line up.
        let base = (5u64 << (self.fails - 1)).min(120);
        let jitter = (crate::now() * 1000.0) as u64 % (base / 4 + 1);
        self.retry_at = Instant::now() + Duration::from_secs(base + jitter);
        self.announced = false;
        let why = if why.contains("upgrade reply") && (why.contains("timed out") || why.contains("os error 11") || why.contains("Resource temporarily")) {
            "no answer to the connection (aisstream.io busy?)".to_string()
        } else {
            why
        };
        self.error = Some(if instant_hangup && why.contains("closed") { format!("{why}: key refused, or aisstream.io trouble") } else { why });
    }

    /// Connects, keeps the subscription matching the view, and reads for a few hundred ms.
    fn step(&mut self, want: &Wanted, fleet: &mut Fleet) {
        let Some(key) = want.key.clone().filter(|k| !k.trim().is_empty()) else {
            self.drop_connection();
            self.key = None;
            self.error = Some(NO_KEY.into());
            std::thread::sleep(Duration::from_millis(250));
            return;
        };
        if self.key.as_deref() != Some(key.as_str()) {
            self.drop_connection();
            self.key = Some(key.clone());
            self.fails = 0;
            self.error = None;
            self.retry_at = Instant::now();
        }
        let Some(boxes) = coarse_boxes(want.view, want.world) else {
            std::thread::sleep(Duration::from_millis(250));
            return;
        };
        if self.ws.is_none() {
            if Instant::now() < self.retry_at {
                std::thread::sleep(Duration::from_millis(250));
                return;
            }
            if !self.announced {
                // Let a snapshot go out saying so first: the handshake can take half a minute.
                self.announced = true;
                self.announce_sent = false;
                // Only the first attempt reads as "connecting"; after a failure the reason stays up.
                if self.last_ok.is_none() && self.fails == 0 {
                    self.error = Some(CONNECTING.into());
                }
                return;
            }
            if !self.announce_sent {
                return;
            }
            let ua = concat!("picket/", env!("CARGO_PKG_VERSION"));
            let started = ws::Client::connect(&self.url, ua, Duration::from_millis(250)).and_then(|mut c| {
                c.send_text(&subscription(&key, &boxes))?;
                Ok(c)
            });
            match started {
                Ok(c) => {
                    self.ws = Some(c);
                    self.boxes = boxes.clone();
                    self.sub_at = Instant::now();
                    self.connected_at = Instant::now();
                    self.msgs_since_connect = 0;
                    self.window = (Instant::now(), 0);
                    self.error = None;
                }
                Err(e) => {
                    self.fail(format!("{e:#}"));
                    return;
                }
            }
        }
        // The view moved into other squares: say so (at most once every few seconds).
        if boxes != self.boxes && self.sub_at.elapsed() > Duration::from_secs(3) {
            let msg = subscription(&key, &boxes);
            if let Some(ws) = self.ws.as_mut()
                && let Err(e) = ws.send_text(&msg)
            {
                self.fail(format!("{e:#}"));
                return;
            }
            self.boxes = boxes;
            self.sub_at = Instant::now();
        }
        let until = Instant::now() + Duration::from_millis(300);
        loop {
            let Some(ws) = self.ws.as_mut() else { return };
            match ws.read() {
                Ok(Some(m)) => {
                    let now = crate::now();
                    if let Some(v) = m.as_str().and_then(|t| serde_json::from_str::<Value>(t).ok()) {
                        match apply_aisstream(fleet, &v, now) {
                            Ok(()) => {
                                self.msgs_since_connect += 1;
                                self.window.1 += 1;
                                self.last_ok = Some(now);
                                self.fails = 0;
                            }
                            Err(e) => self.error = Some(e),
                        }
                    }
                    if Instant::now() >= until {
                        break;
                    }
                }
                Ok(None) => break,
                Err(e) => {
                    self.fail(format!("{e:#}"));
                    break;
                }
            }
        }
        let w = self.window.0.elapsed().as_secs_f64();
        if w >= 30.0 {
            self.rate_per_min = self.window.1 as f64 * 60.0 / w;
            self.window = (Instant::now(), 0);
        }
    }

    /// Whether a snapshot should go out now rather than at the next two-second mark: one is
    /// owed before the handshake starts, since nothing goes out while it runs.
    fn wants_snapshot(&self) -> bool {
        self.ws.is_none() && self.announced && !self.announce_sent
    }

    /// A snapshot with this link's status just went out.
    fn snapshot_sent(&mut self) {
        if self.announced {
            self.announce_sent = true;
        }
    }

    fn status(&self, count: usize) -> FeedStatus {
        let ok = self.ws.is_some() && self.error.is_none();
        let waiting = self.retry_at.saturating_duration_since(Instant::now()).as_secs();
        let detail = if self.ws.is_none() && waiting > 0 && self.error.is_some() {
            Some(format!("trying again in {waiting} s"))
        } else if self.ws.is_some() {
            let rate = if self.rate_per_min > 0.0 || self.window.0.elapsed() > Duration::from_secs(30) {
                format!("{:.0} msg/min", self.rate_per_min)
            } else {
                format!("{} msgs", self.msgs_since_connect)
            };
            let z = if self.ws.as_ref().is_some_and(|w| w.compressed()) { ", compressed" } else { "" };
            Some(format!("{rate}{z}, area {}", fmt_boxes(&self.boxes)))
        } else {
            None
        };
        FeedStatus { count, error: self.error.clone(), last_ok: self.last_ok, detail, ..FeedStatus::new(FeedId::AisStream, ok) }
    }
}

enum DtMsg {
    Vessels(Value),
    Locations(Value),
    Status(FeedStatus),
    Nmea(crate::nmea::AisMsg),
}

fn digitraffic_get(agent: &ureq::Agent, path: &str) -> Result<Value> {
    let url = format!("{}/{path}", digitraffic_url());
    let r = agent.get(&url).set("Accept", "application/json").set("Digitraffic-User", "picket").call();
    let r = match r {
        Ok(r) => r,
        Err(ureq::Error::Status(code, _)) => anyhow::bail!("HTTP {code}"),
        Err(e) => anyhow::bail!("{}", e.to_string().rsplit(": ").next().unwrap_or("network error").chars().take(60).collect::<String>()),
    };
    serde_json::from_reader(r.into_reader()).context("Digitraffic sent something that isn't JSON")
}

fn digitraffic_loop(shared: Shared, stop: Arc<AtomicBool>, tx: Sender<DtMsg>) {
    let agent = crate::feed::agent();
    let mut next = Instant::now();
    let mut vessels_at: Option<Instant> = None;
    let mut last_ok: Option<f64> = None;
    let mut fails = 0u32;
    while !stop.load(Ordering::Relaxed) {
        if Instant::now() >= next {
            let view = shared.lock().map(|w| w.view).unwrap_or(None);
            if !baltic_in_view(view) {
                let st = FeedStatus { idle: true, detail: Some("idle: the scope isn't over the Baltic".into()), last_ok, ..FeedStatus::new(FeedId::Digitraffic, true) };
                let _ = tx.send(DtMsg::Status(st));
                next = Instant::now() + Duration::from_secs(3);
                continue;
            }
            let t0 = Instant::now();
            let mut result = Ok(());
            if vessels_at.is_none_or(|t| t.elapsed() > Duration::from_secs(600)) {
                match digitraffic_get(&agent, "vessels") {
                    Ok(v) => {
                        vessels_at = Some(Instant::now());
                        let _ = tx.send(DtMsg::Vessels(v));
                    }
                    Err(e) => result = Err(e),
                }
            }
            if result.is_ok() {
                match digitraffic_get(&agent, "locations") {
                    Ok(v) => {
                        let _ = tx.send(DtMsg::Locations(v));
                    }
                    Err(e) => result = Err(e),
                }
            }
            let ms = t0.elapsed().as_millis() as u64;
            let st = match result {
                Ok(()) => {
                    fails = 0;
                    last_ok = Some(crate::now());
                    next = Instant::now() + Duration::from_secs(30);
                    FeedStatus { latency_ms: ms, last_ok, detail: Some("northern Baltic · data © Fintraffic, CC BY 4.0".into()), ..FeedStatus::new(FeedId::Digitraffic, true) }
                }
                Err(e) => {
                    fails = (fails + 1).min(4);
                    next = Instant::now() + Duration::from_secs(30 << fails).min(Duration::from_secs(300));
                    FeedStatus { latency_ms: ms, error: Some(format!("{e:#}")), last_ok, ..FeedStatus::new(FeedId::Digitraffic, false) }
                }
            };
            let _ = tx.send(DtMsg::Status(st));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Runs the ship feeds until `stop`, sending the military ships every two seconds. `nmea` are
/// your own AIS receivers (udp://, tcp:// or serial:// URLs); returns what's wrong with them.
pub fn spawn<M: Send + 'static>(shared: Shared, feeds: Vec<FeedId>, nmea: &[String], stop: Arc<AtomicBool>, tx: Sender<M>, wrap: fn(Snapshot) -> M) -> Vec<String> {
    let use_ais = feeds.contains(&FeedId::AisStream);
    let use_dt = feeds.contains(&FeedId::Digitraffic);
    let (dtx, drx) = mpsc::channel();
    let mut errors = vec![];
    let mut links = vec![];
    for u in nmea {
        match crate::link::Endpoint::parse(u) {
            Ok(ep @ (crate::link::Endpoint::Udp(_) | crate::link::Endpoint::Tcp(_) | crate::link::Endpoint::Serial(..))) => {
                let tx = dtx.clone();
                let mut dec = crate::nmea::Decoder::default();
                links.push(crate::link::spawn("sdr-ais", ep, crate::link::Framing::Lines, stop.clone(), move |line| {
                    if let Some(m) = dec.line(line, crate::now()) {
                        let _ = tx.send(DtMsg::Nmea(m));
                    }
                }));
            }
            Ok(other) => errors.push(format!("sdr.ais: {} isn't an AIS source (use udp://, tcp:// or serial://)", other.label())),
            Err(e) => errors.push(format!("sdr.ais: {e:#}")),
        }
    }
    let use_nmea = !links.is_empty();
    if !use_ais && !use_dt && !use_nmea {
        return errors;
    }
    if use_dt {
        let (shared, stop) = (shared.clone(), stop.clone());
        std::thread::Builder::new().name("digitraffic".into()).spawn(move || digitraffic_loop(shared, stop, dtx)).expect("spawning the Digitraffic thread");
    }
    std::thread::Builder::new()
        .name("ships".into())
        .spawn(move || {
            let mut fleet = Fleet::default();
            let mut ais = AisLink::new();
            let mut dt_status: Option<FeedStatus> = None;
            let mut last_snap: Option<Instant> = None;
            let mut last_prune = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let want = shared.lock().map(|w| w.clone()).unwrap_or_default();
                while let Ok(m) = drx.try_recv() {
                    let now = crate::now();
                    match m {
                        DtMsg::Vessels(v) => {
                            apply_digitraffic_vessels(&mut fleet, &v, now);
                        }
                        DtMsg::Locations(v) => {
                            apply_digitraffic_locations(&mut fleet, &v, now);
                        }
                        DtMsg::Status(s) => dt_status = Some(s),
                        DtMsg::Nmea(m) => apply_nmea(&mut fleet, &m, now),
                    }
                }
                if use_ais {
                    ais.step(&want, &mut fleet);
                } else {
                    std::thread::sleep(Duration::from_millis(250));
                }
                let urgent = use_ais && ais.wants_snapshot();
                if urgent || last_snap.is_none_or(|t| t.elapsed() >= SNAPSHOT_EVERY) {
                    last_snap = Some(Instant::now());
                    let now = crate::now();
                    let contacts = fleet.military(now);
                    let count = |bit: u8| contacts.iter().filter(|c| c.feeds & bit != 0).count();
                    let mut statuses = vec![];
                    if use_ais {
                        statuses.push(ais.status(count(FeedId::AisStream.bit())));
                    }
                    if use_nmea {
                        let st: Vec<crate::link::LinkState> = links.iter().filter_map(|l| l.lock().ok().map(|x| x.clone())).collect();
                        let up = st.iter().filter(|l| l.up).count();
                        let mut s = FeedStatus::new(FeedId::SdrAis, up > 0);
                        s.count = count(FeedId::SdrAis.bit());
                        s.last_ok = st.iter().filter_map(|l| l.last).reduce(f64::max);
                        let heard = fleet.ships.values().filter(|x| x.feeds & FeedId::SdrAis.bit() != 0).count();
                        s.detail = Some(format!("{heard} ships heard · {}", st.iter().map(|l| format!("{} {}", l.label, l.records)).collect::<Vec<_>>().join(", ")));
                        if up == 0 {
                            s.error = Some(st.iter().find_map(|l| l.error.clone()).unwrap_or_else(|| crate::ships::CONNECTING.into()));
                        }
                        statuses.push(s);
                    }
                    if use_dt {
                        let mut s = dt_status.clone().unwrap_or_else(|| FeedStatus { idle: true, ..FeedStatus::new(FeedId::Digitraffic, true) });
                        s.count = count(FeedId::Digitraffic.bit());
                        statuses.push(s);
                    }
                    if tx.send(wrap(Snapshot { contacts, statuses, at: now, covers: &[Domain::Sea] })).is_err() {
                        break;
                    }
                    ais.snapshot_sent();
                }
                if last_prune.elapsed() > Duration::from_secs(60) {
                    last_prune = Instant::now();
                    fleet.prune(crate::now());
                }
            }
            ais.drop_connection();
        })
        .expect("spawning the ship thread");
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::milinfo::Role;

    fn msg(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn your_own_receiver_finds_a_warship() {
        let mut f = Fleet::default();
        let pos = crate::nmea::AisMsg { kind: 1, mmsi: 369970123, lat: Some(36.95), lon: Some(-76.33), sog: Some(8.0), cog: Some(10.0), ..Default::default() };
        apply_nmea(&mut f, &pos, 10.0);
        assert!(f.military(10.0).is_empty());
        let st = crate::nmea::AisMsg { kind: 5, mmsi: 369970123, name: Some("USS EXAMPLE".into()), ship_type: Some(35), ..Default::default() };
        apply_nmea(&mut f, &st, 11.0);
        let m = f.military(11.0);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].feeds, FeedId::SdrAis.bit());
        assert_eq!(m[0].gs, Some(8.0));
    }

    #[test]
    fn position_then_static_data_makes_a_military_ship() {
        let mut f = Fleet::default();
        let pos = r#"{"MessageType":"PositionReport","MetaData":{"MMSI":338123456,"ShipName":"GREY HULL 1    ","latitude":36.9,"longitude":-75.8,"time_utc":"2026-11-26 09:00:00 +0000 UTC"},
            "Message":{"PositionReport":{"UserID":338123456,"Valid":true,"Latitude":36.9,"Longitude":-75.8,"Sog":14.2,"Cog":91.5,"TrueHeading":511,"NavigationalStatus":0}}}"#;
        apply_aisstream(&mut f, &msg(pos), 1000.0).unwrap();
        assert!(f.military(1000.0).is_empty(), "nothing says military yet");
        let st = r#"{"MessageType":"ShipStaticData","MetaData":{"MMSI":338123456,"ShipName":"GREY HULL 1"},
            "Message":{"ShipStaticData":{"UserID":338123456,"Valid":true,"Name":"GREY HULL 1@@@@","Type":35,"CallSign":"NABC ","ImoNumber":0,"Destination":"NORFOLK","Dimension":{"A":100,"B":55,"C":10,"D":10}}}}"#;
        apply_aisstream(&mut f, &msg(st), 1001.0).unwrap();
        let m = f.military(1001.0);
        assert_eq!(m.len(), 1);
        let c = &m[0];
        assert_eq!(c.hex, "338123456");
        assert_eq!(c.domain, Domain::Sea);
        assert_eq!(c.callsign.as_deref(), Some("GREY HULL 1"), "padding and @ trimmed");
        assert_eq!(c.reg.as_deref(), Some("NABC"));
        assert_eq!(c.gs, Some(14.2));
        assert_eq!(c.track, Some(91.5));
        let s = c.ship.as_ref().unwrap();
        assert_eq!((s.role, s.ship_type, s.length_m, s.beam_m, s.heading), (Role::Vessel, Some(35), Some(155), Some(20), None));
        assert_eq!(s.dest.as_deref(), Some("NORFOLK"));
        assert_eq!(s.imo, None, "IMO 0 means none");
        assert_eq!(c.pos, Some(LatLon::new(36.9, -75.8)));
    }

    #[test]
    fn a_hull_prefix_is_enough_and_bad_positions_are_ignored() {
        let mut f = Fleet::default();
        let m = r#"{"MessageType":"StandardClassBPositionReport","MetaData":{"MMSI":366999001,"ShipName":"USCG 45601"},
            "Message":{"StandardClassBPositionReport":{"UserID":366999001,"Latitude":91,"Longitude":181,"Sog":102.3,"Cog":360,"TrueHeading":511}}}"#;
        apply_aisstream(&mut f, &msg(m), 10.0).unwrap();
        assert!(f.military(10.0).is_empty(), "no position yet");
        let m = m.replace(r#""Latitude":91,"Longitude":181"#, r#""Latitude":36.9,"Longitude":-76.2"#);
        apply_aisstream(&mut f, &msg(&m), 12.0).unwrap();
        let v = f.military(12.0);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].ship.as_ref().unwrap().role, Role::CoastGuard);
        assert_eq!(v[0].operator.as_deref(), Some("US COAST GUARD"));
        assert_eq!(v[0].gs, None, "102.3 kt means not available");
        assert_eq!(v[0].track, None);
    }

    #[test]
    fn class_b_static_reports_and_server_errors() {
        let mut f = Fleet::default();
        let a = r#"{"MessageType":"StaticDataReport","MetaData":{"MMSI":230117940},"Message":{"StaticDataReport":{"UserID":230117940,"PartNumber":false,"ReportA":{"Valid":true,"Name":"U614"},"ReportB":{"Valid":false}}}}"#;
        let b = r#"{"MessageType":"StaticDataReport","MetaData":{"MMSI":230117940,"Latitude":60.44,"Longitude":22.13},"Message":{"StaticDataReport":{"UserID":230117940,"PartNumber":true,"ReportA":{"Valid":false},"ReportB":{"Valid":true,"ShipType":35,"CallSign":"OJ2222"}}}}"#;
        apply_aisstream(&mut f, &msg(a), 5.0).unwrap();
        apply_aisstream(&mut f, &msg(b), 6.0).unwrap();
        let s = &f.ships[&230117940];
        assert_eq!((s.name.as_deref(), s.ship_type, s.call.as_deref()), (Some("U614"), Some(35), Some("OJ2222")));
        assert_eq!(apply_aisstream(&mut f, &msg(r#"{"error":"Api Key Is Not Valid"}"#), 7.0), Err("Api Key Is Not Valid".into()));
        assert!(apply_aisstream(&mut f, &msg(r#"{"MessageType":"SubscriptionConfirmation","Message":{"CompressionEnabled":true}}"#), 7.0).is_ok());
    }

    #[test]
    fn digitraffic_lists() {
        let mut f = Fleet::default();
        let vessels = r#"[{"mmsi":276425000,"name":"EST WARSHIP N6741","shipType":35,"callSign":"ESQE","imo":0,"destination":"","referencePointA":30,"referencePointB":10,"referencePointC":4,"referencePointD":4},
                          {"mmsi":265609090,"name":"DUNDER","shipType":0}]"#;
        let locs = r#"{"type":"FeatureCollection","features":[
            {"mmsi":276425000,"type":"Feature","geometry":{"type":"Point","coordinates":[24.338928,60.04229]},"properties":{"mmsi":276425000,"sog":7.3,"cog":223.1,"navStat":0,"heading":220,"timestampExternal":1795685163236}},
            {"mmsi":265609090,"type":"Feature","geometry":{"type":"Point","coordinates":[18.0,59.3]},"properties":{"mmsi":265609090,"sog":0.0,"cog":360,"heading":511,"timestampExternal":1795685163236}}]}"#;
        let now = 1795685170.0;
        assert_eq!(apply_digitraffic_vessels(&mut f, &msg(vessels), now), 2);
        assert_eq!(apply_digitraffic_locations(&mut f, &msg(locs), now), 2);
        let m = f.military(now);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].callsign.as_deref(), Some("EST WARSHIP N6741"));
        assert_eq!(m[0].pos, Some(LatLon::new(60.04229, 24.338928)), "GeoJSON is lon, lat");
        assert!((m[0].pos_time - 1795685163.236).abs() < 1e-3);
        assert_eq!(m[0].ship.as_ref().unwrap().length_m, Some(40));
        assert_eq!(m[0].feeds, FeedId::Digitraffic.bit());
    }

    #[test]
    fn the_aisstream_box_is_coarse() {
        // Norfolk, Virginia at 200 NM: whole 10-degree squares, nothing finer.
        let b = coarse_boxes(Some((LatLon::new(36.95, -76.33), 200.0)), false).unwrap();
        assert_eq!(b, vec![[[30.0, -90.0], [50.0, -70.0]]]);
        for bx in &b {
            for c in bx {
                assert_eq!(c[0] % 10.0, 0.0);
                assert_eq!(c[1] % 10.0, 0.0);
            }
        }
        assert_eq!(fmt_boxes(&b), "30N-50N 90W-70W");
        // Across the date line it splits in two.
        let b = coarse_boxes(Some((LatLon::new(52.0, 179.0), 100.0)), false).unwrap();
        assert_eq!(b.len(), 2);
        assert!(b.iter().all(|x| x[0][1] >= -180.0 && x[1][1] <= 180.0));
        // Zoomed right out it's every longitude; asked to, it's the world.
        let b = coarse_boxes(Some((LatLon::new(40.0, -100.0), 5000.0)), false).unwrap();
        assert_eq!(b.len(), 1);
        assert_eq!((b[0][0][1], b[0][1][1], b[0][1][0]), (-180.0, 180.0, 90.0));
        assert_eq!(fmt_boxes(&coarse_boxes(None, true).unwrap()), "WHOLE WORLD");
        assert!(coarse_boxes(None, false).is_none(), "no view yet: ask for nothing");
    }

    #[test]
    fn subscriptions_are_lat_lon_boxes() {
        let s: Value = serde_json::from_str(&subscription("k", &[[[40.0, -80.0], [60.0, -60.0]]])).unwrap();
        assert_eq!(s["APIKey"], "k");
        assert_eq!(s["BoundingBoxes"][0][0][0], 40.0);
        assert_eq!(s["BoundingBoxes"][0][1][1], -60.0);
        assert_eq!(s["FilterMessageTypes"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn pruning_keeps_military_ships_longer() {
        let mut f = Fleet::default();
        let mil = f.ship(366000001, 0.0, 4);
        mil.name = Some("USS TEST".into());
        mil.refresh();
        f.ship(366000002, 0.0, 4).name = Some("MERCHANT".into());
        f.prune(KEEP_OTHER_S + 1.0);
        assert!(f.ships.contains_key(&366000001));
        assert!(!f.ships.contains_key(&366000002));
        f.prune(KEEP_MIL_S + 1.0);
        assert!(f.ships.is_empty());
    }

    #[test]
    fn the_baltic_feed_only_runs_over_the_baltic() {
        assert!(baltic_in_view(Some((LatLon::new(60.1, 24.9), 50.0))));
        assert!(!baltic_in_view(Some((LatLon::new(36.95, -76.33), 200.0))));
        assert!(!baltic_in_view(None));
    }

    #[test]
    fn says_connecting_before_the_handshake_blocks() {
        // Nothing reaches the scope while a handshake runs, and aisstream.io's can take half a
        // minute: the "connecting" snapshot has to go out first.
        let mut link = AisLink::new();
        let want = Wanted { key: Some("k".repeat(40)), view: Some((LatLon::new(36.95, -76.33), 100.0)), world: false };
        let mut fleet = Fleet::default();
        link.step(&want, &mut fleet);
        assert_eq!(link.error.as_deref(), Some(CONNECTING));
        assert!(link.wants_snapshot(), "a snapshot is owed before the handshake");
        link.step(&want, &mut fleet);
        assert!(link.ws.is_none() && link.wants_snapshot(), "no handshake until that snapshot went out");
        link.snapshot_sent();
        assert!(!link.wants_snapshot());
    }
}
