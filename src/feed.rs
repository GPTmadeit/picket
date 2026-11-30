//! Live military traffic. Two free community ADS-B networks publish every aircraft flagged as
//! military in a single global list, so asking for it never tells them where you are. Both are
//! polled and fused: per aircraft, the freshest position wins and gaps are filled from the other.

use crate::geo::LatLon;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FeedId {
    AdsbFi,
    AdsbLol,
    AisStream,
    Digitraffic,
    /// Your own ADS-B receiver (readsb, dump1090, tar1090, SBS-1).
    SdrAdsb,
    /// Your own AIS receiver (NMEA from AIS-catcher, rtl_ais...).
    SdrAis,
    /// Drone Remote ID: Bluetooth, or a receiver sending it on.
    RemoteId,
}

impl FeedId {
    /// The aircraft feeds.
    pub const ALL: [FeedId; 2] = [FeedId::AdsbFi, FeedId::AdsbLol];
    /// The ship feeds.
    pub const SEA: [FeedId; 2] = [FeedId::AisStream, FeedId::Digitraffic];
    /// What your own receivers bring.
    pub const LOCAL: [FeedId; 3] = [FeedId::SdrAdsb, FeedId::SdrAis, FeedId::RemoteId];

    pub fn name(self) -> &'static str {
        match self {
            FeedId::AdsbFi => "adsb.fi",
            FeedId::AdsbLol => "adsb.lol",
            FeedId::AisStream => "aisstream",
            FeedId::Digitraffic => "digitraffic",
            FeedId::SdrAdsb => "sdr-adsb",
            FeedId::SdrAis => "sdr-ais",
            FeedId::RemoteId => "remote-id",
        }
    }

    /// What the footer calls it.
    pub fn short(self) -> &'static str {
        match self {
            FeedId::AdsbFi => "ADSB.FI",
            FeedId::AdsbLol => "ADSB.LOL",
            FeedId::AisStream => "AIS",
            FeedId::Digitraffic => "FI-AIS",
            FeedId::SdrAdsb => "SDR",
            FeedId::SdrAis => "SDR-AIS",
            FeedId::RemoteId => "RID",
        }
    }

    pub fn url(self) -> &'static str {
        match self {
            FeedId::AdsbFi => "https://opendata.adsb.fi/api/v2/mil",
            FeedId::AdsbLol => "https://api.adsb.lol/v2/mil",
            FeedId::AisStream => "wss://stream.aisstream.io/v0/stream",
            FeedId::Digitraffic => "https://meri.digitraffic.fi/api/ais/v1",
            FeedId::SdrAdsb | FeedId::SdrAis | FeedId::RemoteId => "",
        }
    }

    /// The shortest gap between requests a feed's terms allow. adsb.lol gives each client 500
    /// requests a day (one per 173 s); adsb.fi asks for no more than one a second.
    pub fn min_interval(self) -> Duration {
        match self {
            FeedId::AdsbLol => Duration::from_secs(180),
            _ => Duration::ZERO,
        }
    }

    pub fn bit(self) -> u8 {
        match self {
            FeedId::AdsbFi => 1,
            FeedId::AdsbLol => 2,
            FeedId::AisStream => 4,
            FeedId::Digitraffic => 8,
            FeedId::SdrAdsb => 16,
            FeedId::SdrAis => 32,
            FeedId::RemoteId => 64,
        }
    }

    pub fn is_sea(self) -> bool {
        FeedId::SEA.contains(&self) || self == FeedId::SdrAis
    }

    pub fn is_local(self) -> bool {
        FeedId::LOCAL.contains(&self)
    }

    /// The feeds in a `feeds` bit set, by short name ("ADSB.FI+SDR").
    pub fn names_of(bits: u8) -> String {
        let all = FeedId::ALL.into_iter().chain(FeedId::SEA).chain(FeedId::LOCAL);
        all.filter(|f| bits & f.bit() != 0).map(|f| f.short()).collect::<Vec<_>>().join("+")
    }

    pub fn from_name(s: &str) -> Option<FeedId> {
        let s = s.trim().trim_end_matches(".io");
        FeedId::ALL.into_iter().chain(FeedId::SEA).chain(FeedId::LOCAL).find(|f| f.name().eq_ignore_ascii_case(s))
    }
}

/// Air traffic from ADS-B, or ships from AIS.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Domain {
    Air,
    Sea,
    /// Civilian drones heard over Remote ID.
    Drone,
}

impl Domain {
    pub fn bit(self) -> u8 {
        match self {
            Domain::Air => 1,
            Domain::Sea => 2,
            Domain::Drone => 4,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Domain::Air => "AIR",
            Domain::Sea => "SEA",
            Domain::Drone => "UAS",
        }
    }
}

/// What AIS says about a ship beyond where it is.
#[derive(Clone, Debug, PartialEq)]
pub struct ShipInfo {
    pub mmsi: u32,
    pub role: crate::milinfo::Role,
    pub ship_type: Option<u8>,
    pub imo: Option<u32>,
    pub dest: Option<String>,
    pub nav_status: Option<u8>,
    pub length_m: Option<u16>,
    pub beam_m: Option<u16>,
    pub heading: Option<f64>,
}

/// What Remote ID says about a drone beyond where it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DroneInfo {
    /// Serial number or registration, as broadcast.
    pub id: String,
    pub id_type: u8,
    pub ua_type: u8,
    /// 0 undeclared, 1 ground, 2 airborne, 3 emergency, 4 RID failure.
    pub status: u8,
    pub height_m: Option<f64>,
    pub height_agl: bool,
    /// Where the operator is (or the take-off point, see `op_kind`).
    pub op_pos: Option<LatLon>,
    pub op_kind: u8,
    pub operator_id: Option<String>,
    pub self_id: Option<String>,
    pub eu_class: Option<u8>,
    pub mac: Option<String>,
    pub rssi: Option<i32>,
    /// How it was heard: "BLE", "WIFI", "COT", "UDP"...
    pub via: String,
}

/// How much a position can be trusted, from ADS-B's integrity and accuracy figures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Gnss {
    pub nic: Option<u8>,
    pub nac_p: Option<u8>,
    /// readsb noticed the aircraft lose GPS (jamming, spoofing or a fault) this many seconds ago.
    pub lost_ago: Option<f64>,
}

impl Gnss {
    /// readsb saw GPS drop out, or the aircraft reports a low (but not zero, which old
    /// transponders send for "unknown") integrity: often GNSS jamming or spoofing nearby.
    pub fn degraded(&self) -> bool {
        self.lost_ago.is_some_and(|a| a < 600.0) || (self.nic.is_some_and(|n| (1..=4).contains(&n)) && self.nac_p.is_none_or(|n| n < 8))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Altitude {
    Ground,
    Feet(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Adsb,
    Mlat,
    Tisb,
    Adsr,
    ModeS,
    Ais,
    RemoteId,
    Other,
}

impl Source {
    fn parse(s: &str) -> Source {
        match s {
            s if s.starts_with("adsb") => Source::Adsb,
            "mlat" => Source::Mlat,
            s if s.starts_with("tisb") => Source::Tisb,
            s if s.starts_with("adsr") => Source::Adsr,
            "mode_s" => Source::ModeS,
            _ => Source::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Source::Adsb => "ADS-B",
            Source::Mlat => "MLAT",
            Source::Tisb => "TIS-B",
            Source::Adsr => "ADS-R",
            Source::ModeS => "MODE-S",
            Source::Ais => "AIS",
            Source::RemoteId => "REMOTE ID",
            Source::Other => "OTHER",
        }
    }
}

/// One aircraft (or ship) as a feed reported it, normalised. Ships use the same fields where
/// they mean the same thing: `hex` holds the MMSI, `callsign` the ship's name, `reg` its radio
/// call sign, `gs` and `track` its speed and course over ground; the rest is in `ship`.
#[derive(Clone, Debug)]
pub struct Contact {
    pub hex: String,
    pub domain: Domain,
    pub ship: Option<ShipInfo>,
    pub drone: Option<DroneInfo>,
    pub gnss: Option<Gnss>,
    pub callsign: Option<String>,
    pub reg: Option<String>,
    pub icao_type: Option<String>,
    pub desc: Option<String>,
    pub operator: Option<String>,
    pub year: Option<String>,
    pub category: Option<String>,
    pub squawk: Option<String>,
    /// The feed's emergency field, when it's anything but "none".
    pub emergency: Option<String>,
    pub alt: Option<Altitude>,
    pub alt_geom: Option<i32>,
    pub gs: Option<f64>,
    pub track: Option<f64>,
    pub vrate: Option<i32>,
    pub sel_alt: Option<i32>,
    pub mach: Option<f64>,
    pub ias: Option<f64>,
    pub pos: Option<LatLon>,
    /// Unix seconds the position was valid at.
    pub pos_time: f64,
    /// Unix seconds of the last message of any kind.
    pub seen_time: f64,
    /// The position came from the feed's "last known position" fallback.
    pub pos_is_last_known: bool,
    pub source: Source,
    /// Which feeds reported this aircraft (FeedId::bit).
    pub feeds: u8,
}

impl Contact {
    pub fn blank(hex: &str) -> Contact {
        Contact {
            hex: hex.to_string(),
            domain: Domain::Air,
            ship: None,
            drone: None,
            gnss: None,
            callsign: None,
            reg: None,
            icao_type: None,
            desc: None,
            operator: None,
            year: None,
            category: None,
            squawk: None,
            emergency: None,
            alt: None,
            alt_geom: None,
            gs: None,
            track: None,
            vrate: None,
            sel_alt: None,
            mach: None,
            ias: None,
            pos: None,
            pos_time: 0.0,
            seen_time: 0.0,
            pos_is_last_known: false,
            source: Source::Other,
            feeds: 0,
        }
    }

    pub fn is_sea(&self) -> bool {
        self.domain == Domain::Sea
    }

    pub fn is_drone(&self) -> bool {
        self.domain == Domain::Drone
    }

    /// Keeps what one feed knows about an aircraft's identity when a report from another (a
    /// local receiver, say) doesn't carry it.
    pub fn keep_identity_from(&mut self, o: &Contact) {
        macro_rules! keep {
            ($($f:ident),*) => { $( if self.$f.is_none() { self.$f = o.$f.clone(); } )* };
        }
        keep!(callsign, reg, icao_type, desc, operator, year, category);
    }

    /// Ground vehicles and fixed transmitters ride along in the military list; they aren't air traffic.
    pub fn is_surface_thing(&self) -> bool {
        let cat = self.category.as_deref().unwrap_or("");
        let surface_cat = cat.len() == 2 && cat.starts_with('C') && cat != "C0";
        let surface_type = matches!(self.icao_type.as_deref(), Some("TWR" | "GND" | "SERV" | "EMER"));
        surface_cat || surface_type
    }

    /// A name for tight spaces (lists, tags): a ship loses its hull prefix.
    pub fn short_ident(&self) -> String {
        match (&self.ship, &self.callsign) {
            (Some(s), Some(n)) => crate::naval::short_name(n, s.mmsi),
            // A drone serial is long; its tail is what tells two apart.
            _ if self.drone.is_some() => {
                let id = self.ident();
                let n = id.chars().count();
                if n > 8 { id.chars().skip(n - 8).collect() } else { id }
            }
            _ => self.ident(),
        }
    }

    /// The name to show: callsign, else registration, else the address.
    pub fn ident(&self) -> String {
        self.callsign.clone().or_else(|| self.reg.clone()).unwrap_or_else(|| self.hex.to_uppercase())
    }

    fn fill_from(&mut self, o: &Contact) {
        macro_rules! fill {
            ($($f:ident),*) => { $( if self.$f.is_none() { self.$f = o.$f.clone(); } )* };
        }
        fill!(callsign, reg, icao_type, desc, operator, year, category, squawk, emergency, alt, alt_geom, gs, track, vrate, sel_alt, mach, ias, gnss);
        self.seen_time = self.seen_time.max(o.seen_time);
        self.feeds |= o.feeds;
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    let t = match v.get(k)? {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    (!t.is_empty()).then_some(t)
}

fn f(v: &Value, k: &str) -> Option<f64> {
    v.get(k)?.as_f64().filter(|x| x.is_finite())
}

fn i(v: &Value, k: &str) -> Option<i32> {
    f(v, k).map(|x| x.round() as i32)
}

pub fn parse_one(v: &Value, now: f64, feed: u8) -> Option<Contact> {
    let hex = s(v, "hex")?.to_ascii_lowercase();
    let mut c = Contact::blank(&hex);
    // Some transponders send '@' (blank in the six-bit charset) instead of a callsign.
    c.callsign = s(v, "flight").map(|x| x.trim_matches(|ch: char| ch == '@' || ch.is_whitespace()).to_ascii_uppercase()).filter(|x| !x.is_empty());
    c.reg = s(v, "r");
    c.icao_type = s(v, "t").map(|x| x.to_ascii_uppercase());
    c.desc = s(v, "desc");
    c.operator = s(v, "ownOp");
    c.year = s(v, "year");
    c.category = s(v, "category");
    c.squawk = s(v, "squawk");
    c.emergency = s(v, "emergency").filter(|e| e != "none");
    c.alt = match v.get("alt_baro") {
        Some(Value::String(g)) if g == "ground" => Some(Altitude::Ground),
        Some(x) => x.as_f64().filter(|a| a.is_finite()).map(|a| Altitude::Feet(a.round() as i32)),
        None => None,
    };
    c.alt_geom = i(v, "alt_geom");
    c.gs = f(v, "gs");
    c.track = f(v, "track").or_else(|| f(v, "true_heading"));
    c.vrate = i(v, "baro_rate").or_else(|| i(v, "geom_rate"));
    c.sel_alt = i(v, "nav_altitude_mcp").or_else(|| i(v, "nav_altitude_fms"));
    c.mach = f(v, "mach");
    c.ias = f(v, "ias");
    c.source = s(v, "type").map(|t| Source::parse(&t)).unwrap_or(Source::Other);
    c.seen_time = now - f(v, "seen").unwrap_or(0.0).max(0.0);
    c.feeds = feed;
    let gnss = Gnss {
        nic: f(v, "nic").map(|x| x as u8),
        nac_p: f(v, "nac_p").map(|x| x as u8),
        lost_ago: f(v, "gpsOkBefore").map(|t| if t > 1e11 { t / 1000.0 } else { t }).map(|t| (now - t).max(0.0)),
    };
    if gnss != Gnss::default() {
        c.gnss = Some(gnss);
    }
    if let (Some(lat), Some(lon)) = (f(v, "lat"), f(v, "lon")) {
        c.pos = Some(LatLon::new(lat, lon));
        c.pos_time = now - f(v, "seen_pos").unwrap_or(0.0).max(0.0);
    } else if let Some(lp) = v.get("lastPosition") {
        // Only recent ones: an old last-known position isn't worth drawing.
        let age = f(lp, "seen_pos").unwrap_or(f64::MAX);
        if let (Some(lat), Some(lon), true) = (f(lp, "lat"), f(lp, "lon"), age < 180.0) {
            c.pos = Some(LatLon::new(lat, lon));
            c.pos_time = now - age;
            c.pos_is_last_known = true;
        }
    }
    if c.pos.is_some_and(|p| !p.is_valid()) {
        c.pos = None;
    }
    Some(c)
}

/// Parses a readsb-style `{"ac": [...], "now": ms}` response.
pub fn parse(body: &str, feed: u8) -> Result<(Vec<Contact>, f64)> {
    let v: Value = serde_json::from_str(body).context("feed sent something that isn't JSON")?;
    let now = v.get("now").and_then(Value::as_f64).map(|ms| if ms > 1e11 { ms / 1000.0 } else { ms }).unwrap_or_else(crate::now);
    let Some(list) = v.get("ac").or_else(|| v.get("aircraft")).and_then(Value::as_array) else {
        if let Some(msg) = v.get("msg").or_else(|| v.get("error")).and_then(Value::as_str) {
            bail!("feed said: {msg}");
        }
        bail!("feed response has no aircraft list");
    };
    let out = list.iter().filter_map(|a| parse_one(a, now, feed)).filter(|c| !c.is_surface_thing()).collect();
    Ok((out, now))
}

/// Fuses reports of the same aircraft from several feeds.
pub fn merge(lists: Vec<Vec<Contact>>) -> Vec<Contact> {
    let mut by_hex: HashMap<String, Contact> = HashMap::new();
    for c in lists.into_iter().flatten() {
        match by_hex.get_mut(&c.hex) {
            None => {
                by_hex.insert(c.hex.clone(), c);
            }
            Some(have) => {
                let rank = |x: &Contact| (x.pos.is_some() && !x.pos_is_last_known, x.pos.is_some(), x.pos_time, x.seen_time);
                if rank(&c).partial_cmp(&rank(have)) == Some(std::cmp::Ordering::Greater) {
                    let mut better = c;
                    better.fill_from(have);
                    *have = better;
                } else {
                    have.fill_from(&c);
                }
            }
        }
    }
    let mut v: Vec<Contact> = by_hex.into_values().collect();
    v.sort_by(|a, b| a.hex.cmp(&b.hex));
    v
}

#[derive(Clone, Debug)]
pub struct FeedStatus {
    pub id: FeedId,
    pub ok: bool,
    pub count: usize,
    pub latency_ms: u64,
    pub error: Option<String>,
    pub last_ok: Option<f64>,
    /// Not in use right now (a regional feed while you look elsewhere); left out of the footer.
    pub idle: bool,
    /// A line for the help screen's data-link section.
    pub detail: Option<String>,
    /// Something to log as a warning, once (GNSS interference heard by your receiver).
    pub alarm: Option<String>,
}

impl FeedStatus {
    pub fn new(id: FeedId, ok: bool) -> FeedStatus {
        FeedStatus { id, ok, count: 0, latency_ms: 0, error: None, last_ok: None, idle: false, detail: None, alarm: None }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub contacts: Vec<Contact>,
    pub statuses: Vec<FeedStatus>,
    pub at: f64,
    /// The kinds of traffic this snapshot is the whole truth about.
    pub covers: &'static [Domain],
}

pub fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("picket/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// What a feed's rate-limit headers said: requests left, and seconds until the quota refills.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quota {
    pub remaining: Option<u64>,
    pub reset_s: Option<u64>,
}

impl Quota {
    fn read(r: &ureq::Response) -> Quota {
        Quota::from_headers(r.header("x-ratelimit-remaining"), r.header("x-ratelimit-reset").or_else(|| r.header("retry-after")))
    }

    /// "500, 500;w=86400" style values: the first number is the one that counts.
    pub fn from_headers(remaining: Option<&str>, reset: Option<&str>) -> Quota {
        let num = |v: Option<&str>| v.and_then(|v| v.split([',', ';']).next()).and_then(|v| v.trim().parse::<u64>().ok());
        Quota { remaining: num(remaining), reset_s: num(reset) }
    }

    /// How long to wait before the next request so the quota lasts until it refills (keeping a
    /// few requests spare for `picket list` and other copies of picket).
    pub fn pace(&self) -> Option<Duration> {
        let (left, reset) = (self.remaining?, self.reset_s?);
        let usable = left.saturating_sub(10);
        if usable == 0 {
            return Some(Duration::from_secs(reset.max(60)));
        }
        Some(Duration::from_secs_f64(reset as f64 / usable as f64))
    }
}

/// A failed request, and for a 429 how long the feed asked us to stay away.
#[derive(Debug)]
pub struct FetchError {
    pub text: String,
    pub wait: Option<Duration>,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for FetchError {}

/// "3h05m" / "4m" for a wait.
pub fn fmt_wait(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 { format!("{}h{:02}m", s / 3600, (s % 3600) / 60) } else { format!("{}m", s.div_ceil(60).max(1)) }
}

fn fetch(agent: &ureq::Agent, id: FeedId) -> Result<(Vec<Contact>, f64, Quota)> {
    let resp = match agent.get(id.url()).set("Accept", "application/json").call() {
        Ok(r) => r,
        Err(ureq::Error::Status(429, r)) => {
            let q = Quota::read(&r);
            let wait = Duration::from_secs(q.reset_s.unwrap_or(900).clamp(60, 86400));
            return Err(FetchError { text: format!("RATE LIMITED, BACK IN {}", fmt_wait(wait)), wait: Some(wait) }.into());
        }
        Err(ureq::Error::Status(code, r)) => {
            let body = r.into_string().unwrap_or_default();
            let hint: String = body.chars().take(80).collect();
            bail!("HTTP {code} {hint}");
        }
        Err(e) => bail!("{}", short_err(&e.to_string())),
    };
    let quota = Quota::read(&resp);
    let body = resp.into_string().context("reading the feed")?;
    let (list, at) = parse(&body, id.bit())?;
    Ok((list, at, quota))
}

fn short_err(e: &str) -> String {
    let e = e.rsplit(": ").next().unwrap_or(e);
    e.chars().take(60).collect()
}

/// Polls the feeds every `interval` until `stop` is set, sending a fused snapshot each round.
pub fn spawn<M: Send + 'static>(feeds: Vec<FeedId>, interval: Duration, stop: Arc<AtomicBool>, tx: Sender<M>, wrap: fn(Snapshot) -> M) {
    std::thread::Builder::new()
        .name("feed".into())
        .spawn(move || {
            let agent = agent();
            let mut state: HashMap<FeedId, (Option<f64>, u32, Instant)> = HashMap::new();
            // The last good list from a feed polled less often than the others, reused between
            // its polls so what only it sees doesn't blink out.
            let mut held: HashMap<FeedId, (Vec<Contact>, Instant)> = HashMap::new();
            while !stop.load(Ordering::Relaxed) {
                let round = Instant::now();
                let due: Vec<FeedId> = feeds.iter().copied().filter(|f| state.get(f).is_none_or(|s| Instant::now() >= s.2)).collect();
                let results: Vec<(FeedId, Result<(Vec<Contact>, f64, Quota)>, u64)> = std::thread::scope(|sc| {
                    let handles: Vec<_> = due
                        .iter()
                        .map(|&id| {
                            let agent = &agent;
                            sc.spawn(move || {
                                let t = Instant::now();
                                let r = fetch(agent, id);
                                (id, r, t.elapsed().as_millis() as u64)
                            })
                        })
                        .collect();
                    handles.into_iter().filter_map(|h| h.join().ok()).collect()
                });
                let mut statuses = Vec::new();
                let mut lists = Vec::new();
                for (id, r, ms) in results {
                    let st = state.entry(id).or_insert((None, 0, Instant::now()));
                    match r {
                        Ok((list, at, quota)) => {
                            st.0 = Some(at);
                            st.1 = 0;
                            let gap = interval.max(id.min_interval()).max(quota.pace().unwrap_or_default());
                            st.2 = Instant::now() + gap;
                            let detail = (gap > interval * 2).then(|| match quota.remaining {
                                Some(left) => format!("every {}, {left} requests left today", fmt_wait(gap)),
                                None => format!("every {}", fmt_wait(gap)),
                            });
                            statuses.push(FeedStatus { count: list.len(), latency_ms: ms, last_ok: st.0, detail, ..FeedStatus::new(id, true) });
                            if gap > interval {
                                held.insert(id, (list.clone(), Instant::now() + gap + Duration::from_secs(60)));
                            }
                            lists.push(list);
                        }
                        Err(e) => {
                            let asked = e.downcast_ref::<FetchError>().and_then(|f| f.wait);
                            // Back off a failing feed: 2, 4, 8 ... intervals, at most two minutes,
                            // or as long as it asked when it's rate limiting us.
                            st.1 = (st.1 + 1).min(6);
                            let wait = asked.unwrap_or_else(|| (interval * (1 << st.1)).min(Duration::from_secs(120))).max(id.min_interval());
                            st.2 = Instant::now() + wait;
                            held.remove(&id);
                            statuses.push(FeedStatus { latency_ms: ms, error: Some(e.to_string()), last_ok: st.0, ..FeedStatus::new(id, false) });
                        }
                    }
                }
                held.retain(|_, (_, until)| Instant::now() < *until);
                for (id, (list, _)) in &held {
                    if !due.contains(id) {
                        lists.push(list.clone());
                    }
                }
                if !statuses.is_empty() && tx.send(wrap(Snapshot { contacts: merge(lists), statuses, at: crate::now(), covers: &[Domain::Air] })).is_err() {
                    return;
                }
                while round.elapsed() < interval && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .expect("spawning the feed thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotas_pace_requests_to_last_the_day() {
        let q = Quota::from_headers(Some("500"), Some("86400"));
        assert_eq!(q, Quota { remaining: Some(500), reset_s: Some(86400) });
        let p = q.pace().unwrap().as_secs();
        assert!((176..=181).contains(&p), "{p}");
        // Running low: spread what's left over the time to the reset.
        assert_eq!(Quota::from_headers(Some("20"), Some("3600")).pace(), Some(Duration::from_secs(360)));
        // Used up: wait for the reset.
        assert_eq!(Quota::from_headers(Some("3"), Some("7200")).pace(), Some(Duration::from_secs(7200)));
        assert_eq!(Quota::from_headers(None, None).pace(), None);
        assert_eq!(Quota::from_headers(Some("500, 500;w=86400"), Some(" 73909")).remaining, Some(500));
        assert_eq!(fmt_wait(Duration::from_secs(11_100)), "3h05m");
        assert_eq!(FeedId::AdsbLol.min_interval(), Duration::from_secs(180));
    }

    const SAMPLE: &str = r#"{"ac":[
        {"hex":"AE1460","type":"adsb_icao","flight":"RCH871  ","r":"07-7179","t":"C17","dbFlags":1,
         "alt_baro":32000,"gs":451.2,"track":72.3,"baro_rate":-640,"squawk":"0661","emergency":"none",
         "category":"A5","nav_altitude_mcp":30016,"lat":39.5,"lon":-104.5,"seen_pos":1.5,"seen":0.4},
        {"hex":"ae0001","type":"mlat","t":"H60","alt_baro":"ground","lat":39.1,"lon":-104.9,"seen_pos":3,"seen":1},
        {"hex":"ae0002","type":"mode_s","flight":"PUMA21","alt_baro":30000,
         "lastPosition":{"lat":61.8,"lon":22.0,"seen_pos":40}},
        {"hex":"ae0003","type":"mode_s","lastPosition":{"lat":61.8,"lon":22.0,"seen_pos":900}},
        {"hex":"ae0004","type":"adsb_icao","t":"TWR","lat":1,"lon":1},
        {"hex":"ae0005","type":"adsb_icao","category":"C2","lat":1,"lon":1},
        {"hex":"ae0006","emergency":"general","squawk":"7700","lat":95,"lon":1}
    ],"msg":"No error","now":1795602817500}"#;

    #[test]
    fn parses_the_readsb_format() {
        let (list, now) = parse(SAMPLE, 1).unwrap();
        assert_eq!(now, 1795602817.5);
        let get = |h: &str| list.iter().find(|c| c.hex == h).unwrap();
        let a = get("ae1460");
        assert_eq!(a.callsign.as_deref(), Some("RCH871"), "trimmed");
        assert_eq!(a.alt, Some(Altitude::Feet(32000)));
        assert_eq!(a.sel_alt, Some(30016));
        assert_eq!(a.vrate, Some(-640));
        assert_eq!(a.emergency, None, "\"none\" means none");
        assert_eq!(a.source, Source::Adsb);
        assert!((a.pos_time - (now - 1.5)).abs() < 1e-9);
        assert_eq!(get("ae0001").alt, Some(Altitude::Ground));
        assert_eq!(get("ae0001").source, Source::Mlat);
        assert!(get("ae0002").pos_is_last_known);
        assert!(get("ae0003").pos.is_none(), "stale last-known positions are dropped");
        assert!(!list.iter().any(|c| c.hex == "ae0004" || c.hex == "ae0005"), "towers and ground vehicles are filtered");
        let e = get("ae0006");
        assert!(e.pos.is_none(), "impossible latitude is dropped");
        assert_eq!(e.emergency.as_deref(), Some("general"));
    }

    #[test]
    fn errors_are_explained() {
        assert!(parse("<html>", 1).is_err());
        let e = parse(r#"{"error":"Please contact us"}"#, 1).unwrap_err().to_string();
        assert!(e.contains("Please contact us"), "{e}");
    }

    #[test]
    fn merge_prefers_the_fresher_position_and_fills_gaps() {
        let mut a = Contact::blank("ae1");
        a.pos = Some(LatLon::new(1.0, 1.0));
        a.pos_time = 100.0;
        a.desc = Some("Boeing C-17".into());
        a.feeds = 1;
        let mut b = Contact::blank("ae1");
        b.pos = Some(LatLon::new(2.0, 2.0));
        b.pos_time = 105.0;
        b.callsign = Some("RCH1".into());
        b.feeds = 2;
        let m = merge(vec![vec![a.clone()], vec![b.clone()]]);
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].pos, Some(LatLon::new(2.0, 2.0)));
        assert_eq!(m[0].desc.as_deref(), Some("Boeing C-17"), "filled from the other feed");
        assert_eq!(m[0].callsign.as_deref(), Some("RCH1"));
        assert_eq!(m[0].feeds, 3);
        // Order of the lists doesn't matter.
        let m2 = merge(vec![vec![b], vec![a]]);
        assert_eq!(m2[0].pos, Some(LatLon::new(2.0, 2.0)));
        assert_eq!(m2[0].desc.as_deref(), Some("Boeing C-17"));
    }

    #[test]
    fn a_real_position_beats_a_newer_last_known_one() {
        let mut real = Contact::blank("ae2");
        real.pos = Some(LatLon::new(1.0, 1.0));
        real.pos_time = 100.0;
        let mut last = Contact::blank("ae2");
        last.pos = Some(LatLon::new(3.0, 3.0));
        last.pos_time = 200.0;
        last.pos_is_last_known = true;
        let m = merge(vec![vec![last], vec![real]]);
        assert_eq!(m[0].pos, Some(LatLon::new(1.0, 1.0)));
    }

    #[test]
    fn feed_names_round_trip() {
        for f in FeedId::ALL {
            assert_eq!(FeedId::from_name(f.name()), Some(f));
        }
        assert_eq!(FeedId::from_name("ADSB.LOL"), Some(FeedId::AdsbLol));
        assert_eq!(FeedId::from_name("aisstream.io"), Some(FeedId::AisStream));
        assert_eq!(FeedId::from_name("nope"), None);
        for f in FeedId::SEA {
            assert_eq!(FeedId::from_name(f.name()), Some(f));
            assert!(f.is_sea());
        }
    }
}
