//! The analyst's side of picket: where to look a contact up, a watchlist that fires wherever in
//! the world a watched contact turns up, and flags for things that don't add up (positions that
//! jump, GNSS integrity that drops, ship identities that are malformed or change underway,
//! drones flying higher than the rules allow).
//!
//! The flags are prompts to look closer, not findings: a position jump is usually a bad MLAT
//! fix, and a renamed ship usually a crew fixing a typo.

use crate::feed::Contact;
use crate::geo::{self, LatLon};
use crate::tracks::{HistPt, Track};

// ---- lookups ----------------------------------------------------------------------------------

/// Where to look a contact up: (what, URL). The first is the one `y` copies.
pub fn links(c: &Contact, pos: Option<LatLon>) -> Vec<(&'static str, String)> {
    let mut v = vec![];
    if let Some(s) = &c.ship {
        let m = s.mmsi;
        v.push(("MarineTraffic", format!("https://www.marinetraffic.com/en/ais/details/ships/mmsi:{m}")));
        v.push(("VesselFinder", format!("https://www.vesselfinder.com/vessels/details/{}", s.imo.unwrap_or(m))));
        v.push(("MyShipTracking", format!("https://www.myshiptracking.com/vessels/mmsi-{m}")));
        if let Some(imo) = s.imo {
            v.push(("BalticShipping (IMO)", format!("https://www.balticshipping.com/vessel/imo/{imo}")));
        }
        if let Some(n) = &c.callsign {
            v.push(("Web search: name", format!("https://duckduckgo.com/?q={}", enc(&format!("\"{n}\" ship {m}")))));
        }
    } else if let Some(d) = &c.drone {
        if !d.id.is_empty() {
            v.push(("Web search: serial", format!("https://duckduckgo.com/?q={}", enc(&format!("\"{}\"", d.id)))));
        }
        if let Some(op) = d.op_pos {
            v.push(("Map: operator", osm(op)));
        }
    } else {
        let h = c.hex.trim_start_matches('~').to_ascii_lowercase();
        v.push(("adsb.fi globe", format!("https://globe.adsb.fi/?icao={h}")));
        v.push(("adsb.lol globe", format!("https://adsb.lol/?icao={h}")));
        v.push(("ADS-B Exchange", format!("https://globe.adsbexchange.com/?icao={h}")));
        v.push(("Planespotters (hex)", format!("https://www.planespotters.net/hex/{}", h.to_ascii_uppercase())));
        v.push(("hexdb.io record", format!("https://hexdb.io/api/v1/aircraft/{h}")));
        if let Some(r) = &c.reg {
            v.push(("Planespotters (reg)", format!("https://www.planespotters.net/search?q={}", enc(r))));
        }
        if let Some(cs) = &c.callsign {
            v.push(("Web search: callsign", format!("https://duckduckgo.com/?q={}", enc(&format!("\"{cs}\" callsign")))));
        }
    }
    if let Some(p) = pos {
        v.push(("Map: position", osm(p)));
    }
    v
}

fn osm(p: LatLon) -> String {
    format!("https://www.openstreetmap.org/?mlat={:.5}&mlon={:.5}#map=14/{:.5}/{:.5}", p.lat, p.lon, p.lat, p.lon)
}

fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Opens a URL in the desktop's browser.
pub fn open(url: &str) -> std::io::Result<()> {
    let mut cmd = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        std::process::Command::new("xdg-open")
    };
    cmd.arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn().map(|_| ())
}

/// Puts text on the clipboard (Wayland, X11, macOS, Windows). Falls back to the terminal's
/// OSC 52, which most terminals pass on, and says which it used.
pub fn copy(text: &str) -> &'static str {
    use std::io::Write;
    let tools: &[(&str, &[&str])] = if cfg!(target_os = "macos") {
        &[("pbcopy", &[])]
    } else if cfg!(windows) {
        &[("clip", &[])]
    } else {
        &[("wl-copy", &[]), ("xclip", &["-selection", "clipboard"]), ("xsel", &["--clipboard", "--input"])]
    };
    for (tool, args) in tools {
        let child = std::process::Command::new(tool).args(*args).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn();
        if let Ok(mut ch) = child {
            if let Some(mut i) = ch.stdin.take() {
                let _ = i.write_all(text.as_bytes());
            }
            if ch.wait().is_ok_and(|s| s.success()) {
                return "CLIPBOARD";
            }
        }
    }
    let b64 = base64(text.as_bytes());
    let mut out = std::io::stdout();
    let _ = write!(out, "\x1b]52;c;{b64}\x07");
    let _ = out.flush();
    "TERMINAL CLIPBOARD"
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for ch in b.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= ch.len() {
                s.push(T[(n >> (18 - 6 * i)) as usize & 63] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

/// Who made a drone, from the manufacturer code that starts an ANSI/CTA-2063-A serial number.
pub fn drone_maker(serial: &str) -> Option<&'static str> {
    match serial.get(..4)? {
        "1581" => Some("DJI"),
        _ => None,
    }
}

// ---- watchlist --------------------------------------------------------------------------------

/// `*` matches any run of characters; everything else must match, ignoring case.
pub fn glob(pat: &str, s: &str) -> bool {
    let (p, s): (Vec<char>, Vec<char>) = (pat.to_ascii_uppercase().chars().collect(), s.to_ascii_uppercase().chars().collect());
    let (mut pi, mut si, mut star, mut mark) = (0, 0, None, 0);
    while si < s.len() {
        if pi < p.len() && (p[pi] == s[si] || p[pi] == '?') {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = si;
            pi += 1;
        } else if let Some(st) = star {
            pi = st + 1;
            mark += 1;
            si = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// The names a contact goes by, for the watchlist and the filter.
pub fn names(c: &Contact) -> Vec<String> {
    let mut v = vec![c.hex.clone()];
    v.extend(c.callsign.clone());
    v.extend(c.reg.clone());
    if let Some(s) = &c.ship {
        v.push(s.mmsi.to_string());
        v.extend(s.imo.map(|i| i.to_string()));
    }
    if let Some(d) = &c.drone {
        v.push(d.id.clone());
        v.extend(d.operator_id.clone());
        v.extend(d.mac.clone());
    }
    v.retain(|n| !n.is_empty());
    let mut seen = std::collections::HashSet::new();
    v.retain(|n| seen.insert(n.to_ascii_uppercase()));
    v
}

/// The watchlist entry a contact matches, if any.
pub fn watch_hit<'a>(list: &'a [String], c: &Contact) -> Option<&'a String> {
    let names = names(c);
    list.iter().find(|w| {
        let w = w.trim();
        let w = w.split_once(':').filter(|(k, _)| matches!(k.to_ascii_lowercase().as_str(), "hex" | "call" | "reg" | "mmsi" | "imo" | "name" | "drone" | "id")).map(|(_, v)| v).unwrap_or(w);
        !w.is_empty() && names.iter().any(|n| glob(w, n))
    })
}

/// What to add to the watchlist for a contact: the most stable name it has.
pub fn watch_key(c: &Contact) -> String {
    if let Some(s) = &c.ship {
        return s.mmsi.to_string();
    }
    if let Some(d) = &c.drone {
        return if d.id.is_empty() { c.hex.clone() } else { d.id.clone() };
    }
    c.hex.clone()
}

// ---- anomalies --------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    /// The position moved further than the contact could have flown or sailed.
    Jump,
    /// Low GNSS integrity, or readsb saw GPS drop out.
    Gnss,
    /// The IMO number fails its check digit.
    BadImo,
    /// An MMSI no real ship would carry (wrong first digit, or a placeholder like 123456789).
    OddMmsi,
    /// The ship's name changed while being tracked.
    Renamed,
    /// A ship reporting a speed only fast craft make.
    FastShip,
    /// A drone above the 120 m (400 ft) most rules allow.
    High,
    /// A drone broadcasting no operator position.
    NoOperator,
}

impl Flag {
    pub const ALL: [Flag; 8] = [Flag::Jump, Flag::Gnss, Flag::BadImo, Flag::OddMmsi, Flag::Renamed, Flag::FastShip, Flag::High, Flag::NoOperator];

    pub fn bit(self) -> u16 {
        1 << Flag::ALL.iter().position(|f| *f == self).unwrap_or(0)
    }

    pub fn tag(self) -> &'static str {
        match self {
            Flag::Jump => "JUMP",
            Flag::Gnss => "GNSS",
            Flag::BadImo => "IMO✗",
            Flag::OddMmsi => "MMSI?",
            Flag::Renamed => "RENAMED",
            Flag::FastShip => "SOG?",
            Flag::High => ">120M",
            Flag::NoOperator => "NO-OP",
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Flag::Jump => "POSITION JUMP (SPOOFING OR A BAD FIX)",
            Flag::Gnss => "LOW GNSS INTEGRITY (JAMMING OR SPOOFING NEARBY?)",
            Flag::BadImo => "IMO NUMBER FAILS ITS CHECK DIGIT",
            Flag::OddMmsi => "MMSI NO REAL SHIP CARRIES",
            Flag::Renamed => "NAME CHANGED UNDERWAY",
            Flag::FastShip => "IMPLAUSIBLE SPEED FOR A SHIP",
            Flag::High => "DRONE ABOVE 120 M",
            Flag::NoOperator => "NO OPERATOR POSITION BROADCAST",
        }
    }

    pub fn of(bits: u16) -> Vec<Flag> {
        Flag::ALL.into_iter().filter(|f| bits & f.bit() != 0).collect()
    }
}

/// The IMO check: the first six digits weighted 7..2 sum to the seventh, mod 10.
pub fn imo_ok(imo: u32) -> bool {
    if !(1_000_000..10_000_000).contains(&imo) {
        return false;
    }
    let d: Vec<u32> = imo.to_string().bytes().map(|b| (b - b'0') as u32).collect();
    (0..6).map(|i| d[i] * (7 - i as u32)).sum::<u32>() % 10 == d[6]
}

pub fn odd_mmsi(mmsi: u32) -> bool {
    let s = format!("{mmsi:09}");
    let first = s.as_bytes()[0];
    let same = s.bytes().all(|b| b == s.as_bytes()[0]);
    let placeholders = ["123456789", "987654321", "100000000", "999999999"];
    !(b'2'..=b'7').contains(&first) || same || placeholders.contains(&s.as_str())
}

/// The fastest a contact of this kind could plausibly go, in knots.
fn top_speed(c: &Contact) -> f64 {
    if c.ship.is_some() {
        80.0
    } else if c.drone.is_some() {
        200.0
    } else {
        1500.0
    }
}

/// How far the newest position is from the one before, if that's more than the contact could
/// cover in the time (with room for slow updates and MLAT noise). Returns NM.
pub fn jump(prev: &HistPt, pos: LatLon, t: f64, c: &Contact) -> Option<f64> {
    let dt = (t - prev.t).max(1.0);
    let d = geo::range_bearing(prev.pos, pos).0;
    let limit = top_speed(c).max(c.gs.unwrap_or(0.0) * 1.5) * dt / 3600.0 + 5.0;
    (d > limit && dt < 600.0).then_some(d)
}

/// Every flag that holds for a track now.
pub fn assess(t: &Track) -> u16 {
    let c = &t.c;
    let mut bits = 0;
    if t.jump_at.is_some_and(|j| c.pos_time - j < 600.0) {
        bits |= Flag::Jump.bit();
    }
    if c.gnss.is_some_and(|g| g.degraded()) && !t.on_ground() {
        bits |= Flag::Gnss.bit();
    }
    if let Some(s) = &c.ship {
        if s.imo.is_some_and(|i| !imo_ok(i)) {
            bits |= Flag::BadImo.bit();
        }
        if odd_mmsi(s.mmsi) {
            bits |= Flag::OddMmsi.bit();
        }
        if t.renamed_from.is_some() {
            bits |= Flag::Renamed.bit();
        }
        let hsc = s.ship_type.is_some_and(|t| (40..50).contains(&t));
        if c.gs.is_some_and(|g| g > 50.0) && !hsc {
            bits |= Flag::FastShip.bit();
        }
    }
    if let Some(d) = &c.drone {
        if d.height_m.is_some_and(|h| h > 120.0) && (d.height_agl || d.op_kind == 0) {
            bits |= Flag::High.bit();
        }
        if d.op_pos.is_none() {
            bits |= Flag::NoOperator.bit();
        }
    }
    bits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globs() {
        assert!(glob("RCH*", "RCH871"));
        assert!(glob("*kuznetsov*", "ADMIRAL KUZNETSOV"));
        assert!(glob("ae1460", "AE1460"));
        assert!(!glob("ae146", "ae1460"));
        assert!(glob("a?1460", "ae1460"));
        assert!(glob("*", "x"));
        assert!(!glob("RCH*", "XRCH1"));
    }

    #[test]
    fn watchlist_matches_any_name() {
        let mut c = Contact::blank("ae04c5");
        c.callsign = Some("SAM44".into());
        let list = vec!["mmsi:1234".to_string(), "call:SAM*".to_string()];
        assert_eq!(watch_hit(&list, &c).map(String::as_str), Some("call:SAM*"));
        assert!(watch_hit(&["AE04C5".to_string()], &c).is_some());
        assert!(watch_hit(&["ae04c6".to_string()], &c).is_none());
        assert!(watch_hit(&["".to_string(), "  ".to_string()], &c).is_none(), "blank entries match nothing");
        assert_eq!(watch_key(&c), "ae04c5");
    }

    #[test]
    fn identity_checks() {
        assert!(imo_ok(9134270), "EVER DIADEM");
        assert!(imo_ok(9074729));
        assert!(!imo_ok(9134271));
        assert!(!imo_ok(123));
        assert!(!odd_mmsi(366999711));
        assert!(odd_mmsi(123456789));
        assert!(odd_mmsi(111111111));
        assert!(odd_mmsi(970123456), "a SART isn't a ship");
        assert!(odd_mmsi(1234567), "leading zeros: a group call");
    }

    #[test]
    fn jumps_need_more_than_the_contact_can_do() {
        let mut c = Contact::blank("ae1");
        c.gs = Some(450.0);
        let prev = HistPt { t: 0.0, pos: LatLon::new(50.0, 0.0), alt: None };
        assert!(jump(&prev, geo::destination(prev.pos, 90.0, 4.0), 30.0, &c).is_none(), "4 NM in 30 s is fast, but possible");
        assert!(jump(&prev, geo::destination(prev.pos, 90.0, 300.0), 30.0, &c).is_some());
        c.ship = Some(crate::feed::ShipInfo { mmsi: 366999711, role: crate::milinfo::Role::Warship, ship_type: None, imo: None, dest: None, nav_status: None, length_m: None, beam_m: None, heading: None });
        assert!(jump(&prev, geo::destination(prev.pos, 90.0, 40.0), 60.0, &c).is_some(), "40 NM in a minute is no ship");
    }

    #[test]
    fn links_for_each_kind() {
        let mut a = Contact::blank("ae1460");
        a.reg = Some("07-7179".into());
        let l = links(&a, None);
        assert_eq!(l[0].1, "https://globe.adsb.fi/?icao=ae1460");
        assert!(l.iter().any(|(_, u)| u.ends_with("q=07-7179")));
        let mut s = Contact::blank("366999711");
        s.ship = Some(crate::feed::ShipInfo { mmsi: 366999711, role: crate::milinfo::Role::Warship, ship_type: None, imo: Some(9134270), dest: None, nav_status: None, length_m: None, beam_m: None, heading: None });
        let l = links(&s, Some(LatLon::new(1.0, 2.0)));
        assert!(l[0].1.contains("mmsi:366999711"));
        assert!(l[1].1.ends_with("/9134270"));
        assert!(l.last().unwrap().1.contains("mlat=1.00000"));
        assert_eq!(enc("\"A B\"&"), "%22A+B%22%26");
        assert_eq!(base64(b"hello"), "aGVsbG8=");
        assert_eq!(base64(b"hi"), "aGk=");
    }
}
