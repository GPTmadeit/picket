//! Civilian drones, from Remote ID. Every drone sold in the US since 2022 and in the EU since
//! 2024 broadcasts its serial number, position, height and speed, and where its operator is
//! standing (or took off from), over Bluetooth and Wi-Fi. Range is a few hundred metres to a
//! couple of kilometres, so these are only ever drones near one of your receivers.
//!
//! Ways in (`sdr.remote_id` in the config):
//! - `ble`: this computer's Bluetooth adapter, through BlueZ (Linux).
//! - `serial://`, `udp://`, `tcp://`: a receiver passing on what it hears, one record per line:
//!   JSON (picket's own fields, or the field names ESP32 Remote ID receivers and DragonSync
//!   use), or raw Open Drone ID bytes as hex, optionally after the sender's MAC address.
//! - `cot://`: Cursor on Target, as DragonSync / WarDragon and TAK servers send drones.

use crate::feed::{Altitude, Contact, Domain, DroneInfo, FeedId, FeedStatus, Snapshot, Source};
use crate::geo::LatLon;
use crate::link::{self, Endpoint, Framing, State};
use crate::odid::{self, BasicId, Location, Message, System, Uas};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Drones not heard from in this long are forgotten.
pub const KEEP_S: f64 = 120.0;

/// What one record said, and about which drone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    /// The MAC address when there is one (it ties a drone's separate messages together), else
    /// its ID or the CoT uid.
    pub key: String,
    pub msgs: Vec<Message>,
    pub mac: Option<String>,
    pub rssi: Option<i32>,
    pub via: &'static str,
}

#[derive(Clone, Debug, Default)]
pub struct Drone {
    pub uas: Uas,
    pub mac: Option<String>,
    pub rssi: Option<i32>,
    pub via: &'static str,
    pub seen: f64,
    pub pos_time: f64,
}

/// Every drone heard lately, by key.
#[derive(Default)]
pub struct Swarm {
    pub drones: HashMap<String, Drone>,
    pub records: u64,
}

impl Swarm {
    pub fn apply(&mut self, h: Heard, now: f64) {
        self.records += 1;
        if h.key.is_empty() || h.msgs.is_empty() {
            return;
        }
        let d = self.drones.entry(h.key).or_default();
        d.seen = now;
        d.via = h.via;
        if h.mac.is_some() {
            d.mac = h.mac;
        }
        if h.rssi.is_some() {
            d.rssi = h.rssi;
        }
        for m in h.msgs {
            if matches!(m, Message::Location(_)) {
                d.pos_time = now;
            }
            d.uas.apply(m);
        }
    }

    pub fn prune(&mut self, now: f64) {
        self.drones.retain(|_, d| now - d.seen < KEEP_S);
    }

    pub fn contacts(&self, now: f64) -> Vec<Contact> {
        let mut v: Vec<Contact> = self.drones.iter().filter(|(_, d)| now - d.seen < KEEP_S).filter_map(|(k, d)| contact(k, d)).collect();
        v.sort_by(|a, b| a.hex.cmp(&b.hex));
        v
    }
}

fn valid(lat: f64, lon: f64) -> Option<LatLon> {
    let p = LatLon::new(lat, lon);
    (p.is_valid() && !(lat == 0.0 && lon == 0.0)).then_some(p)
}

/// The scope's contact for a drone with a position.
pub fn contact(key: &str, d: &Drone) -> Option<Contact> {
    let loc = d.uas.location.as_ref()?;
    let pos = valid(loc.lat, loc.lon)?;
    let id = d.uas.best_id();
    let safe: String = key.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')).take(40).collect::<String>().to_ascii_lowercase();
    let mut c = Contact::blank(&format!("uas-{safe}"));
    c.domain = Domain::Drone;
    c.callsign = id.map(|b| b.id.to_ascii_uppercase()).or_else(|| d.uas.operator_id.clone()).or_else(|| d.mac.clone().map(|m| m.to_ascii_uppercase()));
    c.reg = d.uas.operator_id.clone();
    c.desc = Some(odid::ua_type_text(d.uas.ua_type()).to_string());
    c.category = Some("B6".into());
    let m_to_ft = |m: f64| (m * 3.28084).round() as i32;
    c.alt = match (loc.status, loc.alt_geo.or(loc.alt_baro)) {
        (1, _) => Some(Altitude::Ground),
        (_, Some(a)) => Some(Altitude::Feet(m_to_ft(a))),
        _ => None,
    };
    c.alt_geom = loc.alt_geo.map(m_to_ft);
    c.gs = loc.speed.map(|s| s * 1.943_844);
    c.track = loc.direction;
    c.vrate = loc.vspeed.map(|v| (v * 196.85).round() as i32);
    c.pos = Some(pos);
    c.pos_time = d.pos_time;
    c.seen_time = d.seen;
    c.source = Source::RemoteId;
    c.feeds = FeedId::RemoteId.bit();
    if loc.status == 3 {
        c.emergency = Some("uas emergency".into());
    }
    let sys = d.uas.system.as_ref();
    c.drone = Some(DroneInfo {
        id: id.map(|b| b.id.clone()).unwrap_or_default(),
        id_type: id.map(|b| b.id_type).unwrap_or(0),
        ua_type: d.uas.ua_type(),
        status: loc.status,
        height_m: loc.height,
        height_agl: loc.height_agl,
        op_pos: sys.and_then(|s| valid(s.op_lat, s.op_lon)),
        op_kind: sys.map(|s| s.op_loc_type).unwrap_or(0),
        operator_id: d.uas.operator_id.clone(),
        self_id: d.uas.self_id.clone(),
        eu_class: sys.and_then(|s| s.eu_class),
        mac: d.mac.clone(),
        rssi: d.rssi,
        via: d.via.to_string(),
    });
    Some(c)
}

fn is_mac(s: &str) -> bool {
    s.len() == 17 && s.split(':').count() == 6 && s.split(':').all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

// ---- JSON ------------------------------------------------------------------------------------

/// Every leaf of a JSON value with its path, lower-cased.
fn flatten(v: &Value, path: &str, out: &mut Vec<(String, String, Value)>) {
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                let k = k.to_ascii_lowercase();
                let p = if path.is_empty() { k.clone() } else { format!("{path}/{k}") };
                if x.is_object() || x.is_array() {
                    flatten(x, &p, out);
                } else {
                    out.push((p, k, x.clone()));
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                flatten(x, path, out);
            }
        }
        _ => {}
    }
}

struct Fields(Vec<(String, String, Value)>);

const OPERATOR_WORDS: [&str; 6] = ["pilot", "operator", "system", "home", "takeoff", "take_off"];

impl Fields {
    fn about_operator(path: &str) -> bool {
        let parent = path.rsplit_once('/').map(|p| p.0).unwrap_or("");
        let leaf = path.rsplit('/').next().unwrap_or(path);
        OPERATOR_WORDS.iter().any(|w| parent.contains(w) || leaf.starts_with(w) || leaf.starts_with("op_"))
    }

    fn find(&self, names: &[&str], operator: Option<bool>) -> Option<&Value> {
        // Exact names first, in the order given.
        names.iter().find_map(|n| self.0.iter().find(|(p, k, _)| k == n && operator.is_none_or(|o| Self::about_operator(p) == o)).map(|x| &x.2))
    }

    fn num(&self, names: &[&str], operator: Option<bool>) -> Option<f64> {
        self.find(names, operator).and_then(|v| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))).filter(|x: &f64| x.is_finite())
    }

    fn text(&self, names: &[&str], operator: Option<bool>) -> Option<String> {
        self.find(names, operator).and_then(|v| match v {
            Value::String(s) => Some(s.trim().to_string()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        }).filter(|s| !s.is_empty())
    }
}

fn ua_type_from(v: Option<&Value>) -> u8 {
    match v {
        Some(Value::Number(n)) => n.as_u64().filter(|t| *t <= 15).unwrap_or(0) as u8,
        Some(Value::String(s)) => {
            let s = s.to_ascii_lowercase();
            if s.contains("heli") || s.contains("multi") || s.contains("rotor") || s.contains("quad") || s.contains("copter") {
                2
            } else if s.contains("vtol") || s.contains("hybrid") {
                4
            } else if s.contains("aeroplane") || s.contains("airplane") || s.contains("fixed") {
                1
            } else if s.contains("glider") {
                6
            } else if s.contains("balloon") {
                8
            } else if s.parse::<u8>().is_ok_and(|t| t <= 15) {
                s.parse().unwrap_or(0)
            } else {
                15 * (!s.is_empty() && s != "none" && s != "undeclared") as u8
            }
        }
        _ => 0,
    }
}

/// A JSON record from a receiver, in whatever reasonable shape it comes.
pub fn parse_json(rec: &str, via: &'static str) -> Option<Heard> {
    let v: Value = serde_json::from_str(rec).ok()?;
    let mut leaves = vec![];
    flatten(&v, "", &mut leaves);
    let f = Fields(leaves);
    let mac = f.text(&["mac", "mac_address", "bssid", "addr", "address", "src", "source_mac"], None).filter(|m| is_mac(m)).map(|m| m.to_ascii_lowercase());
    let rssi = f.num(&["rssi", "rssi_dbm", "signal", "signal_dbm"], None).map(|r| r.round() as i32);
    let mut msgs = vec![];
    // Raw Open Drone ID bytes inside the JSON.
    if let Some(raw) = f.text(&["odid", "raw", "payload", "data", "hex", "msg_hex", "message"], None).and_then(|h| odid::from_hex(&h)) {
        msgs.extend(odid::decode_any(&raw));
    }
    let id_names = ["uas_id", "uasid", "basic_id", "basicid", "serial_number", "serialnumber", "serial", "drone_id", "rid", "id"];
    let id = f.text(&id_names, Some(false));
    if let Some(id) = &id {
        let id_type = match f.text(&["id_type", "idtype"], None).map(|t| t.to_ascii_lowercase()) {
            Some(t) if t.contains("caa") || t.contains("regist") || t == "2" => 2,
            Some(t) if t.contains("utm") || t.contains("uuid") || t == "3" => 3,
            Some(t) if t.contains("session") || t == "4" => 4,
            _ => 1,
        };
        msgs.push(Message::BasicId(BasicId { id_type, ua_type: ua_type_from(f.find(&["ua_type", "uatype", "type", "uav_type", "drone_type"], None)), id: id.chars().take(20).collect() }));
    }
    let lat = f.num(&["drone_lat", "uav_lat", "lat", "latitude"], Some(false));
    let lon = f.num(&["drone_long", "drone_lon", "drone_lng", "uav_lon", "lon", "lng", "long", "longitude"], Some(false));
    if let (Some(lat), Some(lon)) = (lat, lon) {
        let speed = f.num(&["speed_ms", "speed_horizontal", "horizontal_speed", "ground_speed", "drone_speed", "speed"], Some(false));
        let height = f.num(&["height_agl", "height_m", "height", "agl", "alt_agl", "drone_height"], Some(false));
        let agl = f.text(&["height_type"], None).is_none_or(|t| t.to_ascii_lowercase().contains("ground") || t == "1");
        msgs.push(Message::Location(Location {
            status: match f.text(&["status", "op_status", "drone_status"], Some(false)).map(|s| s.to_ascii_lowercase()) {
                Some(s) if s.contains("emerg") || s == "3" => 3,
                Some(s) if s.contains("ground") || s == "1" => 1,
                Some(s) if s.contains("fail") || s == "4" => 4,
                Some(s) if s.contains("air") || s == "2" => 2,
                _ => 0,
            },
            lat,
            lon,
            direction: f.num(&["heading", "direction", "track", "course", "drone_heading"], Some(false)).filter(|d| (0.0..360.0).contains(d)),
            speed: speed.filter(|s| (0.0..250.0).contains(s)),
            vspeed: f.num(&["vspeed_ms", "vert_speed", "vertical_speed", "speed_vertical", "vspeed", "climb"], Some(false)),
            alt_baro: f.num(&["pressure_altitude", "alt_baro", "baro_alt", "altitude_baro"], Some(false)),
            alt_geo: f.num(&["alt_m", "geodetic_altitude", "drone_altitude", "alt_geo", "altitude_geo", "geo_alt", "alt", "altitude"], Some(false)),
            height,
            height_agl: agl,
            tenths: None,
        }));
    }
    let op_lat = f.num(&["op_lat", "pilot_lat", "operator_lat", "home_lat", "takeoff_lat", "lat", "latitude"], Some(true));
    let op_lon = f.num(&["op_lon", "pilot_lon", "pilot_long", "pilot_lng", "operator_lon", "operator_long", "home_lon", "home_long", "takeoff_lon", "lon", "lng", "long", "longitude"], Some(true));
    if let (Some(a), Some(b)) = (op_lat, op_lon) {
        let home = f.0.iter().any(|(p, _, _)| p.contains("home") || p.contains("takeoff")) && !f.0.iter().any(|(p, _, _)| p.contains("pilot") || p.contains("operator"));
        msgs.push(Message::System(System { op_loc_type: if home { 0 } else { 1 }, op_lat: a, op_lon: b, ..Default::default() }));
    }
    if let Some(o) = f.text(&["operator_id", "operatorid", "op_id"], None).or_else(|| f.0.iter().find(|(p, k, _)| p.contains("operator") && k == "id").and_then(|x| x.2.as_str().map(String::from))) {
        msgs.push(Message::OperatorId { id_type: 0, id: o.chars().take(20).collect() });
    }
    if let Some(t) = f.text(&["self_id", "selfid", "description", "desc", "text"], None) {
        msgs.push(Message::SelfId { desc_type: 0, text: t.chars().take(23).collect() });
    }
    let key = mac.clone().or_else(|| msgs.iter().find_map(|m| if let Message::BasicId(b) = m { Some(b.id.clone()) } else { None })).or(id)?;
    Some(Heard { key, msgs, mac, rssi, via })
}

// ---- Cursor on Target -------------------------------------------------------------------------

fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = tag;
    while let Some(i) = rest.find(name) {
        let before = rest[..i].chars().last();
        let after = &rest[i + name.len()..];
        if before.is_none_or(|c| c.is_whitespace()) && after.trim_start().starts_with('=') {
            let a = after.trim_start()[1..].trim_start();
            let q = a.chars().next()?;
            if q == '"' || q == '\'' {
                let body = &a[1..];
                return body.find(q).map(|e| &body[..e]);
            }
        }
        rest = after;
    }
    None
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name}"))?;
    let end = xml[start..].find('>')? + start;
    Some(&xml[start..=end])
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The identity a CoT uid is about: "drone-SN123", "SN123-pilot" and "pilot-SN123" are all SN123.
fn cot_base(uid: &str) -> (String, bool) {
    let mut op = false;
    let parts: Vec<&str> = uid
        .split(['-', '_'])
        .filter(|p| {
            let l = p.to_ascii_lowercase();
            let is_op = matches!(l.as_str(), "pilot" | "operator" | "home" | "takeoff" | "op");
            op |= is_op;
            !is_op && !matches!(l.as_str(), "drone" | "uas" | "uav" | "rid")
        })
        .collect();
    (parts.join("-"), op)
}

/// A CoT event about a drone or its pilot. Picket's own events (uid "picket.…") are skipped,
/// so sending and listening on the same group doesn't loop.
pub fn parse_cot(xml: &str) -> Option<Heard> {
    let ev = tag(xml, "event")?;
    let uid = unescape(attr(ev, "uid")?);
    if uid.starts_with("picket.") {
        return None;
    }
    let typ = attr(ev, "type").unwrap_or("");
    let pt = tag(xml, "point")?;
    let lat: f64 = attr(pt, "lat")?.parse().ok()?;
    let lon: f64 = attr(pt, "lon")?.parse().ok()?;
    let hae = attr(pt, "hae").and_then(|h| h.parse::<f64>().ok()).filter(|h| h.abs() < 9_999_000.0);
    let remarks = xml.find("<remarks").and_then(|i| xml[i..].find('>').map(|j| i + j + 1)).and_then(|s| xml[s..].find("</remarks>").map(|e| unescape(&xml[s..s + e]))).unwrap_or_default();
    let callsign = tag(xml, "contact").and_then(|c| attr(c, "callsign")).map(unescape);
    let (base, op_by_uid) = cot_base(&uid);
    let segs: Vec<&str> = typ.split('-').collect();
    let air = segs.get(2) == Some(&"A");
    let uav = air && segs.iter().skip(3).any(|s| s.eq_ignore_ascii_case("Q"));
    let low = format!("{uid} {remarks} {}", callsign.as_deref().unwrap_or("")).to_ascii_lowercase();
    let says_drone = ["drone", "uas", "uav", "remote id", "remoteid", "rid"].iter().any(|w| low.contains(w));
    let pilot = op_by_uid || typ.starts_with("b-m-p") && (low.contains("pilot") || low.contains("operator") || low.contains("home"));
    if base.is_empty() || !(uav || pilot || (air && says_drone)) {
        return None;
    }
    let mut msgs = vec![];
    if pilot {
        let home = low.contains("home") && !low.contains("pilot");
        msgs.push(Message::System(System { op_loc_type: if home { 0 } else { 1 }, op_lat: lat, op_lon: lon, op_alt_geo: hae, ..Default::default() }));
    } else {
        let trk = tag(xml, "track");
        let course = trk.and_then(|t| attr(t, "course")).and_then(|c| c.parse::<f64>().ok()).filter(|c| (0.0..360.0).contains(c));
        let speed = trk.and_then(|t| attr(t, "speed")).and_then(|c| c.parse::<f64>().ok()).filter(|s| (0.0..250.0).contains(s));
        msgs.push(Message::Location(Location { status: 2, lat, lon, direction: course, speed, alt_geo: hae, ..Default::default() }));
        let id = callsign.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| base.clone());
        msgs.push(Message::BasicId(BasicId { id_type: 1, ua_type: if segs.get(4) == Some(&"F") { 1 } else { 2 }, id: id.chars().take(20).collect() }));
        if !remarks.is_empty() {
            msgs.push(Message::SelfId { desc_type: 0, text: remarks.chars().take(23).collect() });
        }
    }
    Some(Heard { key: base, msgs, mac: None, rssi: None, via: "COT" })
}

/// Any record from a line or datagram source.
pub fn parse_record(rec: &str, via: &'static str) -> Option<Heard> {
    let r = rec.trim();
    if r.starts_with('<') || r.contains("<event") {
        return parse_cot(r);
    }
    if r.starts_with('{') || r.starts_with('[') {
        return parse_json(r, via);
    }
    // "[MAC] HEX": raw Open Drone ID.
    let mut words = r.split_whitespace();
    let first = words.next()?;
    let (mac, hex) = if is_mac(first) { (Some(first.to_ascii_lowercase()), words.collect::<String>()) } else { (None, r.to_string()) };
    let msgs = odid::decode_any(&odid::from_hex(&hex)?);
    if msgs.is_empty() {
        return None;
    }
    let key = mac.clone().or_else(|| msgs.iter().find_map(|m| if let Message::BasicId(b) = m { Some(b.id.clone()) } else { None }))?;
    Some(Heard { key, msgs, mac, rssi: None, via })
}

pub type SharedSwarm = Arc<Mutex<Swarm>>;

/// Starts the Remote ID sources and a thread sending what they hear every second. Returns
/// what's wrong with the configuration.
pub fn spawn<M: Send + 'static>(urls: &[String], stop: Arc<AtomicBool>, tx: Sender<M>, wrap: fn(Snapshot) -> M) -> Vec<String> {
    let swarm: SharedSwarm = Default::default();
    let mut errors = vec![];
    let mut links: Vec<State> = vec![];
    for u in urls {
        let ep = match Endpoint::parse(u) {
            Ok(ep) => ep,
            Err(e) => {
                errors.push(format!("sdr.remote_id: {e:#}"));
                continue;
            }
        };
        let via: &'static str = match &ep {
            Endpoint::Serial(..) => "SERIAL",
            Endpoint::Udp(_) => "UDP",
            Endpoint::Tcp(_) => "TCP",
            Endpoint::Cot(_) | Endpoint::CotTcp(_) => "COT",
            Endpoint::Ble => "BLE",
            _ => "NET",
        };
        match ep {
            Endpoint::Ble => match crate::ble::spawn(swarm.clone(), stop.clone()) {
                Ok(st) => links.push(st),
                Err(e) => errors.push(format!("sdr.remote_id ble: {e:#}")),
            },
            Endpoint::Http(_) | Endpoint::Sbs(_) => errors.push(format!("sdr.remote_id: {u} isn't a Remote ID source (ble, serial://, udp://, tcp:// or cot://)")),
            ep => {
                let framing = if matches!(ep, Endpoint::Cot(_) | Endpoint::CotTcp(_)) { Framing::CotEvents } else { Framing::Lines };
                let sw = swarm.clone();
                links.push(link::spawn("remote-id", ep, framing, stop.clone(), move |rec| {
                    let h = parse_record(rec, via);
                    if let Ok(mut s) = sw.lock() {
                        match h {
                            Some(h) => s.apply(h, crate::now()),
                            None => s.records += 1,
                        }
                    }
                }));
            }
        }
    }
    if links.is_empty() {
        return errors;
    }
    std::thread::Builder::new()
        .name("drones".into())
        .spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let round = Instant::now();
                let now = crate::now();
                let (contacts, heard) = match swarm.lock() {
                    Ok(mut s) => {
                        s.prune(now);
                        (s.contacts(now), s.drones.len())
                    }
                    Err(_) => return,
                };
                let st: Vec<link::LinkState> = links.iter().filter_map(|l| l.lock().ok().map(|x| x.clone())).collect();
                let up = st.iter().filter(|l| l.up).count();
                let mut status = FeedStatus::new(FeedId::RemoteId, up > 0);
                status.count = contacts.len();
                status.last_ok = st.iter().filter_map(|l| l.last).reduce(f64::max);
                status.detail = Some(format!("{heard} drones heard · {}", st.iter().map(|l| format!("{} {}", l.label, l.records)).collect::<Vec<_>>().join(", ")));
                if up == 0 {
                    status.error = Some(st.iter().find_map(|l| l.error.clone()).unwrap_or_else(|| crate::ships::CONNECTING.into()));
                }
                if tx.send(wrap(Snapshot { contacts, statuses: vec![status], at: now, covers: &[Domain::Drone] })).is_err() {
                    return;
                }
                while round.elapsed() < Duration::from_secs(1) && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        })
        .expect("spawning the drone thread");
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::odid::tests as m;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn bluetooth_4_messages_join_up_by_mac() {
        let mut s = Swarm::default();
        let mac = "60:60:1f:aa:bb:cc";
        for msg in [m::basic_id(1, 2, "1581F5FKD229400XXXXX"), m::location(38.8339, -104.8214, 1950.0, 60.0, 90.0, 5.0, 0.5), m::system(38.8330, -104.8200), m::operator_id("USA-OP-12345")] {
            s.apply(parse_record(&format!("{mac} {}", hex(&msg)), "SERIAL").unwrap(), 100.0);
        }
        let c = s.contacts(100.0);
        assert_eq!(c.len(), 1);
        let c = &c[0];
        assert_eq!(c.domain, Domain::Drone);
        assert_eq!(c.hex, "uas-60601faabbcc");
        assert_eq!(c.callsign.as_deref(), Some("1581F5FKD229400XXXXX"));
        assert_eq!(c.short_ident(), "400XXXXX");
        assert_eq!(c.reg.as_deref(), Some("USA-OP-12345"));
        assert_eq!(c.alt, Some(Altitude::Feet(6398)));
        assert!((c.gs.unwrap() - 9.72).abs() < 0.01);
        let d = c.drone.as_ref().unwrap();
        assert_eq!(d.height_m, Some(60.0));
        assert_eq!(d.op_kind, 1);
        assert!(d.op_pos.is_some());
        assert_eq!(d.mac.as_deref(), Some(mac));
        assert_eq!(d.eu_class, Some(2));
        // Forgotten after a while.
        s.prune(100.0 + KEEP_S + 1.0);
        assert!(s.drones.is_empty());
    }

    #[test]
    fn a_drone_without_a_position_isnt_drawn() {
        let mut s = Swarm::default();
        s.apply(parse_record(&hex(&m::basic_id(1, 2, "SN-ONLY")), "UDP").unwrap(), 1.0);
        assert_eq!(s.drones.len(), 1);
        assert!(s.contacts(1.0).is_empty());
    }

    #[test]
    fn picket_json_and_esp32_style_json() {
        let ours = r#"{"id":"1581F5FJD239C00TEST","mac":"60:60:1F:00:11:22","rssi":-71,"lat":38.83,"lon":-104.82,"alt_m":1960,"height_m":85,"speed_ms":12,"heading":271,"vspeed_ms":-1,"op_lat":38.831,"op_lon":-104.821,"ua_type":"multirotor","operator_id":"FIN87astrdge12k8","description":"survey"}"#;
        let h = parse_json(ours, "UDP").unwrap();
        assert_eq!(h.key, "60:60:1f:00:11:22");
        assert_eq!(h.rssi, Some(-71));
        let mut s = Swarm::default();
        s.apply(h, 5.0);
        let c = &s.contacts(5.0)[0];
        let d = c.drone.as_ref().unwrap();
        assert_eq!(d.ua_type, 2);
        assert_eq!(d.operator_id.as_deref(), Some("FIN87astrdge12k8"));
        assert_eq!(d.self_id.as_deref(), Some("survey"));
        assert_eq!(c.track, Some(271.0));
        assert!((d.op_pos.unwrap().lat - 38.831).abs() < 1e-9, "operator position kept apart from the drone's");
        assert!((c.pos.unwrap().lat - 38.83).abs() < 1e-9);

        // The flat shape ESP32 receivers print over USB serial.
        let esp = r#"{"mac":"a4:cf:12:34:56:78","rssi":-60,"drone_lat":51.5,"drone_long":-0.12,"drone_altitude":120,"pilot_lat":51.501,"pilot_long":-0.121,"basic_id":"ABC123XYZ"}"#;
        let mut s = Swarm::default();
        s.apply(parse_json(esp, "SERIAL").unwrap(), 5.0);
        let c = &s.contacts(5.0)[0];
        assert_eq!(c.callsign.as_deref(), Some("ABC123XYZ"));
        assert!((c.drone.as_ref().unwrap().op_pos.unwrap().lon + 0.121).abs() < 1e-9);

        // Nested, DragonSync style: a list of messages by name.
        let nested = r#"[{"Basic ID":{"id_type":"Serial Number (ANSI/CTA-2063-A)","id":"1596F123456789","ua_type":"Helicopter (or Multirotor)","MAC":"de:ad:be:ef:00:01"}},
            {"Location/Vector Message":{"latitude":60.17,"longitude":24.94,"speed":3.5,"vert_speed":0,"geodetic_altitude":80,"height_agl":40,"direction":45}},
            {"System Message":{"latitude":60.171,"longitude":24.941}}]"#;
        let h = parse_json(nested, "UDP").unwrap();
        assert_eq!(h.mac.as_deref(), Some("de:ad:be:ef:00:01"));
        let mut s = Swarm::default();
        s.apply(h, 5.0);
        let c = &s.contacts(5.0)[0];
        assert!((c.pos.unwrap().lat - 60.17).abs() < 1e-9);
        let d = c.drone.as_ref().unwrap();
        assert!((d.op_pos.unwrap().lat - 60.171).abs() < 1e-9);
        assert_eq!(d.ua_type, 2);
        assert_eq!(d.height_m, Some(40.0));

        // Raw bytes inside JSON.
        let raw = format!(r#"{{"mac":"01:02:03:04:05:06","odid":"{}"}}"#, hex(&m::pack(&[m::basic_id(1, 1, "SNRAW"), m::location(1.0, 2.0, 100.0, 50.0, 10.0, 20.0, 0.0)])));
        let h = parse_json(&raw, "UDP").unwrap();
        assert_eq!(h.msgs.len(), 2);
    }

    #[test]
    fn cot_drones_and_their_pilots() {
        let drone = r#"<?xml version="1.0" encoding="UTF-8"?><event version="2.0" uid="drone-1581F5FKD229400XXXXX" type="a-u-A-M-H-Q" how="m-g" time="2026-11-30T10:00:00Z" start="2026-11-30T10:00:00Z" stale="2026-11-30T10:01:00Z"><point lat="38.8339" lon="-104.8214" hae="1950" ce="9999999" le="9999999"/><detail><track course="90.0" speed="5.0"/><remarks>RSSI -70 &amp; more</remarks></detail></event>"#;
        let pilot = r#"<event version="2.0" uid="pilot-1581F5FKD229400XXXXX" type="b-m-p-s-m" how="m-g"><point lat="38.833" lon="-104.82" hae="0"/><detail><contact callsign="Pilot"/></detail></event>"#;
        let friend = r#"<event version="2.0" uid="ANDROID-abc" type="a-f-G-U-C" how="m-g"><point lat="38.9" lon="-104.9" hae="0"/></event>"#;
        let ours = r#"<event version="2.0" uid="picket.ae1460" type="a-u-A-M-F-Q" how="m-g"><point lat="1" lon="1" hae="0"/></event>"#;
        let mut s = Swarm::default();
        s.apply(parse_record(drone, "COT").unwrap(), 10.0);
        s.apply(parse_record(pilot, "COT").unwrap(), 10.0);
        assert!(parse_record(friend, "COT").is_none(), "only drones");
        assert!(parse_record(ours, "COT").is_none(), "picket's own output is skipped");
        let c = s.contacts(10.0);
        assert_eq!(c.len(), 1, "drone and pilot are one track: {:?}", s.drones.keys().collect::<Vec<_>>());
        let d = c[0].drone.as_ref().unwrap();
        assert!((d.op_pos.unwrap().lat - 38.833).abs() < 1e-9);
        assert_eq!(d.self_id.as_deref(), Some("RSSI -70 & more"));
        assert_eq!(c[0].track, Some(90.0));
        assert_eq!(attr("<point lat='1.5' lon=\"2\"/>", "lat"), Some("1.5"));
        assert_eq!(attr("<event xuid=\"no\" uid=\"yes\"/>", "uid"), Some("yes"));
    }
}
