//! Aircraft from your own ADS-B receiver: an RTL-SDR (or any SDR) running readsb, dump1090,
//! dump1090-fa, tar1090 or anything that speaks SBS-1. A receiver hears every aircraft in
//! radio range, so picket keeps the military ones (the database flag readsb sets, the address
//! blocks air forces use, military callsigns) plus anything flying as a drone (emitter
//! category B6). The rest is only counted, and used to watch for GNSS interference: when many
//! aircraft around you report low position integrity at once, something is jamming or spoofing.

use crate::feed::{self, Altitude, Contact, FeedId, FeedStatus, Snapshot};
use crate::geo::LatLon;
use crate::link::{self, Endpoint, Framing, State};
use crate::milinfo;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Aircraft not heard from in this long are forgotten.
const KEEP_S: f64 = 60.0;

/// Whether a locally heard aircraft is one picket shows.
pub fn wanted(c: &Contact, db_flags: u64) -> bool {
    db_flags & 1 != 0 || milinfo::in_military_block(&c.hex) || c.callsign.as_deref().is_some_and(milinfo::military_callsign) || c.category.as_deref() == Some("B6")
}

/// One line of SBS-1 (BaseStation) output folded into what's known.
pub fn apply_sbs(map: &mut HashMap<String, Contact>, line: &str, now: f64) -> bool {
    let f: Vec<&str> = line.split(',').map(str::trim).collect();
    if f.len() < 11 || f[0] != "MSG" {
        return false;
    }
    let hex = f[4].to_ascii_lowercase();
    if milinfo::parse_hex(&hex).is_none() {
        return false;
    }
    let c = map.entry(hex.clone()).or_insert_with(|| Contact::blank(&hex));
    c.seen_time = now;
    c.feeds |= FeedId::SdrAdsb.bit();
    c.source = feed::Source::Adsb;
    let get = |i: usize| f.get(i).copied().filter(|s| !s.is_empty());
    let num = |i: usize| get(i).and_then(|s| s.parse::<f64>().ok()).filter(|x| x.is_finite());
    if let Some(cs) = get(10).map(|s| s.trim_matches('@').to_ascii_uppercase()).filter(|s| !s.is_empty()) {
        c.callsign = Some(cs);
    }
    let ground = get(21).is_some_and(|g| g == "-1" || g == "1");
    if let Some(a) = num(11) {
        c.alt = Some(if ground { Altitude::Ground } else { Altitude::Feet(a.round() as i32) });
    } else if ground {
        c.alt = Some(Altitude::Ground);
    }
    if let Some(g) = num(12) {
        c.gs = Some(g);
    }
    if let Some(t) = num(13) {
        c.track = Some(t);
    }
    if let (Some(la), Some(lo)) = (num(14), num(15)) {
        let p = LatLon::new(la, lo);
        if p.is_valid() && !(la == 0.0 && lo == 0.0) {
            c.pos = Some(p);
            c.pos_time = now;
        }
    }
    if let Some(v) = num(16) {
        c.vrate = Some(v.round() as i32);
    }
    if let Some(sq) = get(17) {
        c.squawk = Some(sq.to_string());
        c.emergency = milinfo::emergency_squawk(sq).map(|e| e.to_ascii_lowercase());
    }
    true
}

/// A readsb/dump1090 `aircraft.json`, with each aircraft's database flags.
pub fn parse_json(body: &str) -> anyhow::Result<(Vec<(Contact, u64)>, f64)> {
    let v: Value = serde_json::from_str(body)?;
    let now = v.get("now").and_then(Value::as_f64).map(|t| if t > 1e11 { t / 1000.0 } else { t }).unwrap_or_else(crate::now);
    let list = v.get("aircraft").or_else(|| v.get("ac")).and_then(Value::as_array).ok_or_else(|| anyhow::anyhow!("no aircraft list in the receiver's JSON"))?;
    let bit = FeedId::SdrAdsb.bit();
    Ok((list.iter().filter_map(|a| feed::parse_one(a, now, bit).map(|c| (c, a.get("dbFlags").and_then(Value::as_u64).unwrap_or(0)))).collect(), now))
}

/// What the receiver heard this round, besides the contacts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    pub aircraft: usize,
    pub with_pos: usize,
    pub wanted: usize,
    /// Airborne aircraft reporting integrity figures, and how many of those look degraded.
    pub gnss_known: usize,
    pub gnss_bad: usize,
}

impl Heard {
    /// A warning worth logging: a good share of the aircraft around you lost GNSS integrity.
    pub fn gnss_alarm(&self) -> Option<String> {
        (self.gnss_known >= 4 && self.gnss_bad * 4 >= self.gnss_known && self.gnss_bad >= 2)
            .then(|| format!("GNSS INTERFERENCE? {} OF {} AIRCRAFT HEARD LOCALLY REPORT LOW POSITION INTEGRITY", self.gnss_bad, self.gnss_known))
    }
}

pub fn tally(all: &[(Contact, u64)]) -> Heard {
    let mut h = Heard { aircraft: all.len(), ..Default::default() };
    for (c, db) in all {
        h.with_pos += c.pos.is_some() as usize;
        h.wanted += (c.pos.is_some() && wanted(c, *db)) as usize;
        let airborne = !matches!(c.alt, Some(Altitude::Ground));
        if let Some(g) = c.gnss.filter(|_| airborne)
            && (g.nic.is_some() || g.lost_ago.is_some())
        {
            h.gnss_known += 1;
            h.gnss_bad += g.degraded() as usize;
        }
    }
    h
}

struct Source {
    ep: Endpoint,
    state: State,
    /// SBS: what the stream has said so far.
    sbs: Option<Arc<Mutex<HashMap<String, Contact>>>>,
    /// JSON: the last good poll.
    json: Vec<(Contact, u64)>,
    json_at: Option<Instant>,
}

/// Polls and listens to the receivers until `stop`, sending what they hear every second.
pub fn spawn<M: Send + 'static>(urls: &[String], stop: Arc<AtomicBool>, tx: Sender<M>, wrap: fn(Snapshot) -> M) -> Vec<String> {
    let mut errors = vec![];
    let mut sources = vec![];
    for u in urls {
        match Endpoint::parse(u) {
            Ok(ep @ (Endpoint::Http(_) | Endpoint::Sbs(_) | Endpoint::Tcp(_))) => {
                let mut s = Source { state: Arc::new(Mutex::new(link::LinkState { label: ep.label(), ..Default::default() })), ep: ep.clone(), sbs: None, json: vec![], json_at: None };
                if !matches!(ep, Endpoint::Http(_)) {
                    let map: Arc<Mutex<HashMap<String, Contact>>> = Default::default();
                    let m = map.clone();
                    s.state = link::spawn("sdr-sbs", ep, Framing::Lines, stop.clone(), move |line| {
                        if let Ok(mut m) = m.lock() {
                            apply_sbs(&mut m, line, crate::now());
                        }
                    });
                    s.sbs = Some(map);
                }
                sources.push(s);
            }
            Ok(other) => errors.push(format!("sdr.adsb: {} isn't an ADS-B source (use http:// for aircraft.json or sbs:// for port 30003)", other.label())),
            Err(e) => errors.push(format!("sdr.adsb: {e:#}")),
        }
    }
    if sources.is_empty() {
        return errors;
    }
    std::thread::Builder::new()
        .name("sdr-adsb".into())
        .spawn(move || {
            let agent = ureq::AgentBuilder::new().timeout(Duration::from_secs(3)).build();
            let mut said_alarm = false;
            while !stop.load(Ordering::Relaxed) {
                let round = Instant::now();
                let now = crate::now();
                let mut all: Vec<(Contact, u64)> = vec![];
                let mut errs = vec![];
                let mut up = 0;
                for s in &mut sources {
                    match (&s.ep, &s.sbs) {
                        (Endpoint::Http(url), _) => match agent.get(url).call().map_err(|e| e.to_string()).and_then(|r| r.into_string().map_err(|e| e.to_string())).and_then(|b| parse_json(&b).map_err(|e| e.to_string())) {
                            Ok((list, _)) => {
                                s.json = list;
                                s.json_at = Some(Instant::now());
                                if let Ok(mut st) = s.state.lock() {
                                    st.up = true;
                                    st.error = None;
                                    st.records += 1;
                                    st.last = Some(now);
                                }
                            }
                            Err(e) => {
                                if s.json_at.is_some_and(|t| t.elapsed() > Duration::from_secs(KEEP_S as u64)) {
                                    s.json.clear();
                                }
                                if let Ok(mut st) = s.state.lock() {
                                    st.up = false;
                                    st.error = Some(e.rsplit(": ").next().unwrap_or(&e).chars().take(60).collect());
                                }
                            }
                        },
                        (_, Some(map)) => {
                            if let Ok(mut m) = map.lock() {
                                m.retain(|_, c| now - c.seen_time < KEEP_S);
                                all.extend(m.values().cloned().map(|c| (c, 0)));
                            }
                        }
                        _ => {}
                    }
                    all.extend(s.json.iter().cloned());
                    if let Ok(st) = s.state.lock() {
                        if st.up {
                            up += 1;
                        } else if let Some(e) = &st.error {
                            errs.push(format!("{}: {e}", st.label));
                        }
                    }
                }
                let heard = tally(&all);
                let contacts: Vec<Contact> = feed::merge(vec![all.iter().filter(|(c, db)| c.pos.is_some() && wanted(c, *db)).map(|(c, _)| c.clone()).collect()]);
                let alarm = heard.gnss_alarm();
                let mut st = FeedStatus::new(FeedId::SdrAdsb, up > 0);
                st.count = contacts.len();
                st.error = (up == 0).then(|| errs.join("; ")).filter(|e| !e.is_empty()).or_else(|| (up == 0).then(|| crate::ships::CONNECTING.into()));
                st.last_ok = (up > 0).then_some(now);
                st.detail = Some(format!(
                    "{} aircraft heard, {} with position, {} kept{}",
                    heard.aircraft,
                    heard.with_pos,
                    heard.wanted,
                    if heard.gnss_known > 0 { format!(" · GNSS {} of {} low integrity", heard.gnss_bad, heard.gnss_known) } else { String::new() }
                ));
                // Said once when it starts, not every second.
                st.alarm = match (&alarm, said_alarm) {
                    (Some(a), false) => Some(a.clone()),
                    _ => None,
                };
                said_alarm = alarm.is_some();
                if tx.send(wrap(Snapshot { contacts, statuses: vec![st], at: now, covers: &[] })).is_err() {
                    return;
                }
                while round.elapsed() < Duration::from_secs(1) && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        })
        .expect("spawning the receiver thread");
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::Gnss;

    #[test]
    fn sbs_lines_build_up_an_aircraft() {
        let mut m = HashMap::new();
        assert!(apply_sbs(&mut m, "MSG,1,111,11111,AE1460,111111,2026/11/30,10:00:00.000,2026/11/30,10:00:00.000,RCH871  ,,,,,,,,,,,", 100.0));
        assert!(apply_sbs(&mut m, "MSG,3,111,11111,AE1460,111111,2026/11/30,10:00:00.000,2026/11/30,10:00:00.000,,32000,,,38.80,-104.70,,,0,0,0,0", 101.0));
        assert!(apply_sbs(&mut m, "MSG,4,111,11111,AE1460,111111,,,,,,,451.0,72.5,,,-640,,,,,0", 102.0));
        assert!(apply_sbs(&mut m, "MSG,6,111,11111,AE1460,111111,,,,,,,,,,,,7700,0,1,0,0", 103.0));
        assert!(!apply_sbs(&mut m, "SEL,,496,2286,4CA4E5,27215,2010/02/19,18:06:07.710,2010/02/19,18:06:07.710,RYR1427", 104.0));
        let c = &m["ae1460"];
        assert_eq!(c.callsign.as_deref(), Some("RCH871"));
        assert_eq!(c.alt, Some(Altitude::Feet(32000)));
        assert_eq!(c.pos, Some(LatLon::new(38.8, -104.7)));
        assert_eq!((c.gs, c.track, c.vrate), (Some(451.0), Some(72.5), Some(-640)));
        assert_eq!(c.squawk.as_deref(), Some("7700"));
        assert!(c.emergency.is_some());
        assert!(wanted(c, 0), "a US military address");
    }

    #[test]
    fn the_receivers_json_keeps_military_and_drones_and_counts_the_rest() {
        let body = r#"{"now":1795602817.5,"aircraft":[
            {"hex":"a1b2c3","flight":"UAL123 ","alt_baro":35000,"lat":39.1,"lon":-104.1,"nic":8,"nac_p":10,"seen_pos":0.5},
            {"hex":"a1b2c4","flight":"SWA9   ","alt_baro":33000,"lat":39.2,"lon":-104.2,"nic":2,"nac_p":3},
            {"hex":"a1b2c5","alt_baro":31000,"lat":39.3,"lon":-104.3,"nic":0,"nac_p":0,"gpsOkBefore":1795602700.0},
            {"hex":"a1b2c6","alt_baro":30000,"lat":39.4,"lon":-104.4,"nic":7,"nac_p":9},
            {"hex":"a00001","flight":"N123AB","dbFlags":1,"alt_baro":5000,"lat":39.5,"lon":-104.5},
            {"hex":"a00002","category":"B6","alt_baro":400,"lat":39.6,"lon":-104.6},
            {"hex":"43c6e1","flight":"ASCOT41","alt_baro":21000,"lat":52.0,"lon":-1.0},
            {"hex":"a00003","flight":"DAL1","alt_baro":1000}
        ]}"#;
        let (all, now) = parse_json(body).unwrap();
        assert_eq!(now, 1795602817.5);
        let kept: Vec<&str> = all.iter().filter(|(c, db)| c.pos.is_some() && wanted(c, *db)).map(|(c, _)| c.hex.as_str()).collect();
        assert_eq!(kept, vec!["a00001", "a00002", "43c6e1"]);
        let h = tally(&all);
        assert_eq!((h.aircraft, h.with_pos, h.wanted), (8, 7, 3));
        assert_eq!((h.gnss_known, h.gnss_bad), (4, 2), "low NIC, and readsb's GPS-loss mark");
        assert!(h.gnss_alarm().is_some());
        assert_eq!(Heard { gnss_known: 40, gnss_bad: 2, ..Default::default() }.gnss_alarm(), None, "a couple of old transponders isn't jamming");
        let g = all.iter().find(|(c, _)| c.hex == "a1b2c5").unwrap().0.gnss.unwrap();
        assert!((g.lost_ago.unwrap() - 117.5).abs() < 1e-6);
        assert_eq!(Gnss { nic: Some(0), nac_p: Some(0), lost_ago: None }.degraded(), false, "zero means unknown");
    }
}
