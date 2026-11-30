//! Cursor on Target out: what picket tracks, as CoT events for ATAK, WinTAK or iTAK on your
//! network (`cot_out = "udp://239.2.3.1:6969"`, the SA multicast group, or a unicast
//! address). Every contact goes out with an unknown affiliation: knowing whose aircraft it is
//! isn't the same as knowing it's friendly. uids start "picket." so picket ignores its own
//! events if it's also listening to that group for drones.

use crate::geo::LatLon;
use crate::milinfo::Role;
use crate::tracks::Track;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};

pub struct Out {
    sock: UdpSocket,
    to: SocketAddr,
    pub sent: u64,
    pub error: Option<String>,
}

impl Out {
    pub fn open(url: &str) -> anyhow::Result<Out> {
        let hp = url.trim().strip_prefix("udp://").ok_or_else(|| anyhow::anyhow!("cot_out {url:?}: write it as udp://host:port"))?;
        let to = hp.to_socket_addrs()?.next().ok_or_else(|| anyhow::anyhow!("cot_out {url:?}: can't read the address"))?;
        let sock = UdpSocket::bind(if to.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" })?;
        if to.ip().is_multicast() {
            let _ = sock.set_multicast_ttl_v4(1);
        }
        sock.set_nonblocking(true)?;
        Ok(Out { sock, to, sent: 0, error: None })
    }

    pub fn send(&mut self, xml: &str) {
        match self.sock.send_to(xml.as_bytes(), self.to) {
            Ok(_) => {
                self.sent += 1;
                self.error = None;
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }
}

/// The CoT type for a contact (MIL-STD-2525 by way of CoT), affiliation unknown.
pub fn cot_type(t: &Track) -> &'static str {
    match t.info.role {
        Role::Warship | Role::Auxiliary | Role::Vessel => "a-u-S-C",
        Role::CoastGuard => "a-u-S-N",
        Role::Helo => "a-u-A-M-H",
        Role::Uav => "a-u-A-M-F-Q",
        Role::Drone => match t.c.drone.as_ref().map(|d| d.ua_type) {
            Some(1) | Some(6) => "a-u-A-C-F-q",
            _ => "a-u-A-C-H-q",
        },
        Role::Fighter => "a-u-A-M-F-F",
        Role::Bomber => "a-u-A-M-F-B",
        Role::Tanker => "a-u-A-M-F-K",
        Role::Transport => "a-u-A-M-F-C",
        Role::Isr => "a-u-A-M-F-R",
        Role::Trainer => "a-u-A-M-F-T",
        _ => "a-u-A-M-F",
    }
}

fn iso(t: f64) -> String {
    chrono::DateTime::from_timestamp(t as i64, ((t.fract() * 1e9) as u32).min(999_999_999)).map(|d| d.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()).unwrap_or_default()
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// One event for a track at `pos`, valid for `stale_s`.
pub fn event(t: &Track, pos: LatLon, now: f64, stale_s: f64) -> String {
    let uid = format!("picket.{}", t.c.hex);
    let hae = t.c.alt_geom.or(t.alt_ft()).map(|f| f as f64 * 0.3048).unwrap_or(9_999_999.0);
    let speed = t.c.gs.map(|g| g * 0.514_444).unwrap_or(0.0);
    let course = t.c.track.unwrap_or(0.0);
    let mut remarks = format!("{} {}", t.info.role.name(), t.type_name());
    if let Some(n) = t.notable {
        remarks.push_str(&format!(" | {n}"));
    }
    if let Some(e) = t.emergency() {
        remarks.push_str(&format!(" | EMERGENCY {e}"));
    }
    for f in crate::osint::Flag::of(t.flags) {
        remarks.push_str(&format!(" | {}", f.words()));
    }
    let via = crate::feed::FeedId::names_of(t.c.feeds);
    remarks.push_str(&if via.is_empty() { " | picket".to_string() } else { format!(" | via {via} (picket)") });
    let ev = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><event version=\"2.0\" uid=\"{}\" type=\"{}\" how=\"m-g\" time=\"{}\" start=\"{}\" stale=\"{}\"><point lat=\"{:.6}\" lon=\"{:.6}\" hae=\"{:.1}\" ce=\"{}\" le=\"9999999.0\"/><detail><contact callsign=\"{}\"/><track course=\"{:.1}\" speed=\"{:.2}\"/><remarks>{}</remarks>",
        esc(&uid),
        cot_type(t),
        iso(now),
        iso(now),
        iso(now + stale_s),
        pos.lat,
        pos.lon,
        hae,
        if t.is_drone() { "10.0" } else { "50.0" },
        esc(&t.c.short_ident()),
        course,
        speed,
        esc(&remarks)
    );
    ev + "</detail></event>"
}

/// A marker for a drone's operator (or take-off point).
pub fn operator_event(t: &Track, now: f64, stale_s: f64) -> Option<String> {
    let d = t.c.drone.as_ref()?;
    let p = d.op_pos?;
    let what = crate::odid::op_loc_text(d.op_kind);
    Some(format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><event version=\"2.0\" uid=\"picket.{}.op\" type=\"a-u-G\" how=\"m-g\" time=\"{}\" start=\"{}\" stale=\"{}\"><point lat=\"{:.6}\" lon=\"{:.6}\" hae=\"9999999.0\" ce=\"10.0\" le=\"9999999.0\"/><detail><contact callsign=\"{} {}\"/><remarks>{} of drone {}</remarks></detail></event>",
        esc(&t.c.hex),
        iso(now),
        iso(now),
        iso(now + stale_s),
        p.lat,
        p.lon,
        esc(&t.c.short_ident()),
        if d.op_kind == 0 { "HOME" } else { "OP" },
        what,
        esc(&d.id)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::{Altitude, Contact};

    #[test]
    fn events_are_well_formed_and_read_back_as_ours() {
        let mut c = Contact::blank("ae1460");
        c.callsign = Some("RCH<871>".into());
        c.icao_type = Some("C17".into());
        c.alt = Some(Altitude::Feet(32000));
        c.gs = Some(450.0);
        c.track = Some(72.0);
        c.pos = Some(LatLon::new(38.8, -104.7));
        let mut tracks = crate::tracks::Tracks::default();
        tracks.apply(crate::feed::Snapshot { contacts: vec![c], statuses: vec![], at: 0.0, covers: &[] }, 0.0);
        let t = tracks.get("ae1460").unwrap();
        let ev = event(t, LatLon::new(38.8, -104.7), 1_795_602_817.5, 30.0);
        assert!(ev.contains("uid=\"picket.ae1460\""));
        assert!(ev.contains("type=\"a-u-A-M-F-C\""), "{ev}");
        assert!(ev.contains("callsign=\"RCH&lt;871&gt;\""));
        assert!(ev.contains("time=\"2026-11-25T10:33:37.500Z\""), "{ev}");
        assert!(ev.contains("hae=\"9753.6\""));
        assert!(ev.ends_with("</event>"));
        assert!(crate::drones::parse_cot(&ev).is_none(), "picket doesn't read its own events back as drones");
    }
}
