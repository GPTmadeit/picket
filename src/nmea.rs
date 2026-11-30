//! AIS from your own receiver: NMEA 0183 `!AIVDM` sentences, as AIS-catcher, rtl_ais,
//! OpenCPN, gpsd, a dAISy or any hardware AIS receiver send them. Only the messages that say
//! where a ship is and what it is are decoded: 1-3 and 18/19 (positions), 5 and 24 (names,
//! types, sizes) and 27 (long-range positions).

use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AisMsg {
    pub kind: u8,
    pub mmsi: u32,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub sog: Option<f64>,
    pub cog: Option<f64>,
    pub hdg: Option<f64>,
    pub nav: Option<u8>,
    pub name: Option<String>,
    pub call: Option<String>,
    pub imo: Option<u32>,
    pub ship_type: Option<u8>,
    pub dest: Option<String>,
    pub len_m: Option<u16>,
    pub beam_m: Option<u16>,
    /// The sentence was `!AIVDO`: the receiver's own ship.
    pub own: bool,
}

struct Bits(Vec<u8>);

impl Bits {
    fn from_armor(payload: &str, fill: usize) -> Option<Bits> {
        let mut v = Vec::with_capacity(payload.len() * 6);
        for c in payload.bytes() {
            let mut x = c.checked_sub(48)?;
            if x > 40 {
                x = x.checked_sub(8)?;
            }
            if x > 63 {
                return None;
            }
            for i in (0..6).rev() {
                v.push((x >> i) & 1);
            }
        }
        v.truncate(v.len().saturating_sub(fill));
        Some(Bits(v))
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn u(&self, start: usize, n: usize) -> Option<u32> {
        if start + n > self.0.len() {
            return None;
        }
        Some(self.0[start..start + n].iter().fold(0u32, |a, b| (a << 1) | *b as u32))
    }

    fn i(&self, start: usize, n: usize) -> Option<i32> {
        let u = self.u(start, n)?;
        let shift = 32 - n as u32;
        Some(((u << shift) as i32) >> shift)
    }

    fn text(&self, start: usize, chars: usize) -> Option<String> {
        let mut s = String::with_capacity(chars);
        for k in 0..chars {
            let Some(c) = self.u(start + k * 6, 6) else { break };
            s.push(if c < 32 { (c as u8 + 64) as char } else { c as u8 as char });
        }
        let t = s.trim_end_matches(['@', ' ']).trim().to_string();
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        (!t.is_empty() && !t.chars().all(|c| c == '@')).then_some(t)
    }
}

fn latlon(lon: Option<i32>, lat: Option<i32>, div: f64) -> (Option<f64>, Option<f64>) {
    let (lon, lat) = (lon.map(|v| v as f64 / div), lat.map(|v| v as f64 / div));
    match (lat, lon) {
        (Some(la), Some(lo)) if la.abs() <= 90.0 && lo.abs() <= 180.0 && !(la == 0.0 && lo == 0.0) => (Some(la), Some(lo)),
        _ => (None, None),
    }
}

fn sog(v: Option<u32>) -> Option<f64> {
    v.filter(|v| *v < 1023).map(|v| v as f64 / 10.0)
}

fn cog(v: Option<u32>) -> Option<f64> {
    v.filter(|v| *v < 3600).map(|v| v as f64 / 10.0)
}

fn hdg(v: Option<u32>) -> Option<f64> {
    v.filter(|v| *v < 360).map(|v| v as f64)
}

fn dims(b: &Bits, at: usize) -> (Option<u16>, Option<u16>) {
    let g = |o, n| b.u(at + o, n).unwrap_or(0);
    let (len, beam) = (g(0, 9) + g(9, 9), g(18, 6) + g(24, 6));
    ((len > 0 && len < 600).then_some(len as u16), (beam > 0 && beam < 100).then_some(beam as u16))
}

fn decode_bits(b: &Bits) -> Option<AisMsg> {
    let kind = b.u(0, 6)? as u8;
    let mmsi = b.u(8, 30)?;
    if mmsi == 0 {
        return None;
    }
    let mut m = AisMsg { kind, mmsi, ..Default::default() };
    match kind {
        1..=3 => {
            m.nav = b.u(38, 4).map(|v| v as u8).filter(|v| *v < 15);
            m.sog = sog(b.u(50, 10));
            (m.lat, m.lon) = latlon(b.i(61, 28), b.i(89, 27), 600_000.0);
            m.cog = cog(b.u(116, 12));
            m.hdg = hdg(b.u(128, 9));
        }
        18 | 19 => {
            m.sog = sog(b.u(46, 10));
            (m.lat, m.lon) = latlon(b.i(57, 28), b.i(85, 27), 600_000.0);
            m.cog = cog(b.u(112, 12));
            m.hdg = hdg(b.u(124, 9));
            if kind == 19 && b.len() >= 301 {
                m.name = b.text(143, 20);
                m.ship_type = b.u(263, 8).map(|v| v as u8).filter(|t| (1..100).contains(t));
                (m.len_m, m.beam_m) = dims(b, 271);
            }
        }
        5 => {
            if b.len() < 420 {
                return None;
            }
            m.imo = b.u(40, 30).filter(|i| (1_000_000..10_000_000).contains(i));
            m.call = b.text(70, 7);
            m.name = b.text(112, 20);
            m.ship_type = b.u(232, 8).map(|v| v as u8).filter(|t| (1..100).contains(t));
            (m.len_m, m.beam_m) = dims(b, 240);
            m.dest = b.text(302, 20);
        }
        24 => match b.u(38, 2)? {
            0 => m.name = b.text(40, 20),
            1 => {
                m.ship_type = b.u(40, 8).map(|v| v as u8).filter(|t| (1..100).contains(t));
                m.call = b.text(90, 7);
                (m.len_m, m.beam_m) = dims(b, 132);
            }
            _ => return None,
        },
        27 => {
            m.nav = b.u(40, 4).map(|v| v as u8).filter(|v| *v < 15);
            (m.lat, m.lon) = latlon(b.i(44, 18), b.i(62, 17), 600.0);
            m.sog = b.u(79, 6).filter(|v| *v < 63).map(|v| v as f64);
            m.cog = b.u(85, 9).filter(|v| *v < 360).map(|v| v as f64);
        }
        _ => return None,
    }
    Some(m)
}

fn checksum_ok(s: &str) -> bool {
    let Some((body, cs)) = s.rsplit_once('*') else { return true };
    let Ok(want) = u8::from_str_radix(cs.trim().get(..2).unwrap_or(""), 16) else { return false };
    body.bytes().skip(1).fold(0u8, |a, b| a ^ b) == want
}

/// Puts multi-sentence messages back together.
#[derive(Default)]
pub struct Decoder {
    parts: HashMap<(String, String), (usize, Vec<Option<String>>, usize, f64)>,
    pub bad: u64,
    pub good: u64,
}

impl Decoder {
    /// Feeds one line (a tag block in front is fine). Returns a message when one is complete.
    pub fn line(&mut self, line: &str, now: f64) -> Option<AisMsg> {
        let s = line.trim();
        let s = &s[s.find(['!', '$'])?..];
        let own = s.get(3..6) == Some("VDO");
        if s.get(3..6) != Some("VDM") && !own {
            return None;
        }
        if !checksum_ok(s) {
            self.bad += 1;
            return None;
        }
        let body = s.split('*').next()?;
        let f: Vec<&str> = body.split(',').collect();
        if f.len() < 7 {
            self.bad += 1;
            return None;
        }
        let (count, num) = (f[1].parse::<usize>().ok()?, f[2].parse::<usize>().ok()?);
        let fill = f[6].trim().parse::<usize>().unwrap_or(0);
        let payload = f[5].to_string();
        let msg = if count <= 1 {
            Bits::from_armor(&payload, fill).and_then(|b| decode_bits(&b))
        } else {
            if !(1..=count).contains(&num) || count > 9 {
                return None;
            }
            self.parts.retain(|_, p| now - p.3 < 10.0);
            let key = (f[3].to_string(), f[4].to_string());
            let e = self.parts.entry(key.clone()).or_insert_with(|| (count, vec![None; count], 0, now));
            if e.0 != count {
                *e = (count, vec![None; count], 0, now);
            }
            e.1[num - 1] = Some(payload);
            if num == count {
                e.2 = fill;
            }
            if e.1.iter().any(|p| p.is_none()) {
                return None;
            }
            let (_, parts, fill, _) = self.parts.remove(&key)?;
            let all: String = parts.into_iter().flatten().collect();
            Bits::from_armor(&all, fill).and_then(|b| decode_bits(&b))
        };
        match msg {
            Some(mut m) => {
                m.own = own;
                self.good += 1;
                Some(m)
            }
            None => {
                self.bad += 1;
                None
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Armors bits the way a transmitter would.
    fn armor(bits: &[u8]) -> (String, usize) {
        let fill = (6 - bits.len() % 6) % 6;
        let mut b = bits.to_vec();
        b.extend(std::iter::repeat_n(0, fill));
        let s = b
            .chunks(6)
            .map(|c| {
                let v = c.iter().fold(0u8, |a, x| (a << 1) | x);
                (if v < 40 { v + 48 } else { v + 56 }) as char
            })
            .collect();
        (s, fill)
    }

    fn put(bits: &mut Vec<u8>, v: i64, n: usize) {
        for i in (0..n).rev() {
            bits.push(((v >> i) & 1) as u8);
        }
    }

    fn put_text(bits: &mut Vec<u8>, s: &str, n: usize) {
        let mut cs: Vec<u8> = s.bytes().map(|c| if c >= 64 { c - 64 } else { c }).collect();
        cs.resize(n, 0);
        for c in cs {
            put(bits, c as i64, 6);
        }
    }

    fn sentence(payload: &str, fill: usize, count: usize, num: usize, seq: &str) -> String {
        let body = format!("!AIVDM,{count},{num},{seq},A,{payload},{fill}");
        let cs = body.bytes().skip(1).fold(0u8, |a, b| a ^ b);
        format!("{body}*{cs:02X}")
    }

    #[test]
    fn decodes_the_gpsd_reference_position_report() {
        // From the gpsd AIVDM/AIVDO protocol notes.
        let mut d = Decoder::default();
        let m = d.line("!AIVDM,1,1,,B,177KQJ5000G?tO`K>RA1wUbN0TKH,0*5C", 0.0).expect("decodes");
        assert_eq!(m.kind, 1);
        assert_eq!(m.mmsi, 477553000);
        assert_eq!(m.nav, Some(5));
        assert!((m.lat.unwrap() - 47.582833).abs() < 1e-5, "{:?}", m.lat);
        assert!((m.lon.unwrap() + 122.345832).abs() < 1e-5, "{:?}", m.lon);
        assert_eq!(m.sog, Some(0.0));
        assert_eq!(m.cog, Some(51.0));
        assert_eq!(m.hdg, Some(181.0));
    }

    #[test]
    fn decodes_the_gpsd_reference_static_report_in_two_parts() {
        let mut d = Decoder::default();
        assert!(d.line("!AIVDM,2,1,1,A,55?MbV02;H;s<HtKR20EHE:0@T4@Dn2222222216L961O5Gf0NSQEp6ClRp8,0*1C", 0.0).is_none());
        let m = d.line("!AIVDM,2,2,1,A,88888888880,2*25", 0.5).expect("second part completes it");
        assert_eq!(m.kind, 5);
        assert_eq!(m.mmsi, 351759000);
        assert_eq!(m.name.as_deref(), Some("EVER DIADEM"));
        assert_eq!(m.call.as_deref(), Some("3FOF8"));
        assert_eq!(m.imo, Some(9134270));
        assert_eq!(m.ship_type, Some(70));
        assert_eq!(m.dest.as_deref(), Some("NEW YORK"));
        assert_eq!(m.len_m, Some(295));
        assert_eq!(m.beam_m, Some(32));
    }

    #[test]
    fn class_b_and_part_24_round_trip() {
        let mut b = vec![];
        put(&mut b, 18, 6);
        put(&mut b, 0, 2);
        put(&mut b, 338123456, 30);
        put(&mut b, 0, 8);
        put(&mut b, 123, 10); // 12.3 kt
        put(&mut b, 0, 1);
        put(&mut b, (-76.3 * 600_000.0) as i64, 28);
        put(&mut b, (36.95 * 600_000.0) as i64, 27);
        put(&mut b, 2705, 12);
        put(&mut b, 511, 9);
        put(&mut b, 0, 35);
        let (p, fill) = armor(&b);
        let mut d = Decoder::default();
        let m = d.line(&sentence(&p, fill, 1, 1, ""), 0.0).unwrap();
        assert_eq!((m.kind, m.mmsi, m.sog, m.cog, m.hdg), (18, 338123456, Some(12.3), Some(270.5), None));
        assert!((m.lat.unwrap() - 36.95).abs() < 1e-5 && (m.lon.unwrap() + 76.3).abs() < 1e-5);

        let mut b = vec![];
        put(&mut b, 24, 6);
        put(&mut b, 0, 2);
        put(&mut b, 338123456, 30);
        put(&mut b, 0, 2);
        put_text(&mut b, "CG RESOLUTE", 20);
        let (p, fill) = armor(&b);
        let m = d.line(&format!("\\s:local,c:1795602817*00\\{}", sentence(&p, fill, 1, 1, "")), 0.0).unwrap();
        assert_eq!(m.name.as_deref(), Some("CG RESOLUTE"), "a tag block in front is skipped");
    }

    #[test]
    fn bad_sentences_are_counted_not_decoded() {
        let mut d = Decoder::default();
        assert!(d.line("!AIVDM,1,1,,B,177KQJ5000G?tO`K>RA1wUbN0TKH,0*5D", 0.0).is_none(), "wrong checksum");
        assert!(d.line("$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,46.9,M,,*47", 0.0).is_none());
        assert!(d.line("garbage", 0.0).is_none());
        assert_eq!(d.bad, 1);
    }
}
