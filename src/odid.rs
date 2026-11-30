//! Open Drone ID (ASTM F3411-22a, the format behind FAA Remote ID and EU direct remote
//! identification). A drone broadcasts 25-byte messages over Bluetooth and Wi-Fi: who it is
//! (Basic ID), where it is (Location/Vector), where its operator is (System), and a few others.
//! Over Bluetooth 4 each advertisement carries one message; Bluetooth 5 and Wi-Fi carry a pack.

pub const MSG_LEN: usize = 25;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BasicId {
    /// 0 none, 1 serial number (ANSI/CTA-2063-A), 2 CAA registration, 3 UTM UUID, 4 session ID.
    pub id_type: u8,
    pub ua_type: u8,
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Location {
    /// 0 undeclared, 1 ground, 2 airborne, 3 emergency, 4 Remote ID system failure.
    pub status: u8,
    pub lat: f64,
    pub lon: f64,
    pub direction: Option<f64>,
    /// Metres per second.
    pub speed: Option<f64>,
    pub vspeed: Option<f64>,
    /// Metres.
    pub alt_baro: Option<f64>,
    pub alt_geo: Option<f64>,
    pub height: Option<f64>,
    /// The height is above ground level (else above the take-off point).
    pub height_agl: bool,
    /// Tenths of a second past the hour.
    pub tenths: Option<u16>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct System {
    /// 0 take-off point, 1 live GNSS position of the operator, 2 fixed location.
    pub op_loc_type: u8,
    pub op_lat: f64,
    pub op_lon: f64,
    pub op_alt_geo: Option<f64>,
    pub area_count: u16,
    pub area_radius_m: u16,
    /// EU class (0 undeclared, 1 = C0 ... 7 = C6) when the classification type is EU.
    pub eu_class: Option<u8>,
    /// Unix seconds.
    pub timestamp: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Message {
    BasicId(BasicId),
    Location(Location),
    Auth,
    SelfId { desc_type: u8, text: String },
    System(System),
    OperatorId { id_type: u8, id: String },
}

/// Everything known about one drone, put together from its messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Uas {
    pub ids: Vec<BasicId>,
    pub location: Option<Location>,
    pub self_id: Option<String>,
    pub system: Option<System>,
    pub operator_id: Option<String>,
}

impl Uas {
    pub fn apply(&mut self, m: Message) {
        match m {
            Message::BasicId(b) => {
                if let Some(have) = self.ids.iter_mut().find(|x| x.id_type == b.id_type) {
                    *have = b;
                } else {
                    self.ids.push(b);
                }
            }
            Message::Location(l) => self.location = Some(l),
            Message::SelfId { text, .. } => self.self_id = Some(text).filter(|t| !t.is_empty()),
            Message::System(s) => self.system = Some(s),
            Message::OperatorId { id, .. } => self.operator_id = Some(id).filter(|t| !t.is_empty()),
            Message::Auth => {}
        }
    }

    /// The best identity: a serial number, else a registration, else anything.
    pub fn best_id(&self) -> Option<&BasicId> {
        [1u8, 2, 3, 4].iter().find_map(|t| self.ids.iter().find(|b| b.id_type == *t && !b.id.is_empty())).or_else(|| self.ids.iter().find(|b| !b.id.is_empty()))
    }

    pub fn ua_type(&self) -> u8 {
        self.ids.iter().map(|b| b.ua_type).find(|t| *t != 0).unwrap_or(0)
    }
}

pub fn ua_type_text(t: u8) -> &'static str {
    match t {
        1 => "AEROPLANE",
        2 => "MULTIROTOR / HELICOPTER",
        3 => "GYROPLANE",
        4 => "HYBRID VTOL",
        5 => "ORNITHOPTER",
        6 => "GLIDER",
        7 => "KITE",
        8 => "FREE BALLOON",
        9 => "CAPTIVE BALLOON",
        10 => "AIRSHIP",
        11 => "PARACHUTE",
        12 => "ROCKET",
        13 => "TETHERED POWERED",
        14 => "GROUND OBSTACLE",
        15 => "OTHER",
        _ => "UNDECLARED",
    }
}

pub fn id_type_text(t: u8) -> &'static str {
    match t {
        1 => "SERIAL",
        2 => "CAA REG",
        3 => "UTM UUID",
        4 => "SESSION",
        _ => "ID",
    }
}

pub fn status_text(s: u8) -> &'static str {
    match s {
        1 => "ON GROUND",
        2 => "AIRBORNE",
        3 => "EMERGENCY",
        4 => "RID SYSTEM FAILURE",
        _ => "STATUS UNDECLARED",
    }
}

pub fn op_loc_text(t: u8) -> &'static str {
    match t {
        1 => "OPERATOR (LIVE)",
        2 => "OPERATOR (FIXED)",
        _ => "TAKE-OFF POINT",
    }
}

fn text(b: &[u8]) -> String {
    let s: String = b.iter().take_while(|c| **c != 0).map(|&c| if (0x20..0x7f).contains(&c) { c as char } else { ' ' }).collect();
    s.trim().to_string()
}

fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// Altitudes are sent as half metres above -1000 m; 0 means unknown.
fn alt(v: u16) -> Option<f64> {
    (v != 0).then(|| v as f64 * 0.5 - 1000.0)
}

fn coord(v: u32) -> f64 {
    v as i32 as f64 * 1e-7
}

/// Seconds from the Unix epoch to 2019-01-01 00:00 UTC, the epoch of the System message.
const EPOCH_2019: f64 = 1_546_300_800.0;

/// Decodes one 25-byte message. A message pack gives several.
pub fn decode(b: &[u8]) -> Vec<Message> {
    if b.len() < MSG_LEN {
        return vec![];
    }
    let kind = b[0] >> 4;
    match kind {
        0 => vec![Message::BasicId(BasicId { id_type: b[1] >> 4, ua_type: b[1] & 0x0f, id: text(&b[2..22]) })],
        1 => {
            let flags = b[1];
            let ew = flags & 0x02 != 0;
            let mult = flags & 0x01 != 0;
            let dir = b[2] as f64 + if ew { 180.0 } else { 0.0 };
            let speed = match (b[3], mult) {
                (255, _) => None,
                (v, false) => Some(v as f64 * 0.25),
                (v, true) => Some(v as f64 * 0.75 + 255.0 * 0.25),
            };
            let vs = b[4] as i8;
            let (lat, lon) = (coord(le32(b, 5)), coord(le32(b, 9)));
            let tenths = le16(b, 21);
            vec![Message::Location(Location {
                status: flags >> 4,
                lat,
                lon,
                direction: (dir < 360.0).then_some(dir),
                speed,
                vspeed: (vs != 63).then(|| vs as f64 * 0.5),
                alt_baro: alt(le16(b, 13)),
                alt_geo: alt(le16(b, 15)),
                height: alt(le16(b, 17)),
                height_agl: flags & 0x04 != 0,
                tenths: (tenths <= 36000).then_some(tenths),
            })]
        }
        2 => vec![Message::Auth],
        3 => vec![Message::SelfId { desc_type: b[1], text: text(&b[2..25]) }],
        4 => {
            let flags = b[1];
            let ts = le32(b, 20);
            let class_type = (flags >> 2) & 0x07;
            vec![Message::System(System {
                op_loc_type: flags & 0x03,
                op_lat: coord(le32(b, 2)),
                op_lon: coord(le32(b, 6)),
                area_count: le16(b, 10),
                area_radius_m: b[12] as u16 * 10,
                eu_class: (class_type == 1).then_some(b[17] & 0x0f),
                op_alt_geo: alt(le16(b, 18)),
                timestamp: (ts != 0).then(|| EPOCH_2019 + ts as f64),
            })]
        }
        5 => vec![Message::OperatorId { id_type: b[1], id: text(&b[2..22]) }],
        0xf => {
            let (size, n) = (b[1] as usize, b[2] as usize);
            if size != MSG_LEN || n > 10 {
                return vec![];
            }
            (0..n).filter_map(|i| b.get(3 + i * MSG_LEN..3 + (i + 1) * MSG_LEN)).filter(|m| m[0] >> 4 != 0xf).flat_map(decode).collect()
        }
        _ => vec![],
    }
}

/// The application code that follows it.
pub const APP_CODE: u8 = 0x0d;

/// Decodes the service data of a Bluetooth advertisement (what follows the 0xFFFA UUID):
/// the application code, a counter, then a message or a message pack.
pub fn decode_service_data(d: &[u8]) -> Vec<Message> {
    match d {
        [APP_CODE, _counter, rest @ ..] => decode(rest),
        _ => vec![],
    }
}

/// Finds Open Drone ID in a raw advertisement or Wi-Fi vendor element, as hex or bytes:
/// tries the bytes as a bare message, as service data, and after the UUID or the Wi-Fi OUI.
pub fn decode_any(b: &[u8]) -> Vec<Message> {
    if b.first() == Some(&APP_CODE) {
        let m = decode_service_data(b);
        if !m.is_empty() {
            return m;
        }
    }
    // Service data AD structure: len, 0x16, 0xFA, 0xFF, app code, counter, message.
    if let Some(i) = b.windows(3).position(|w| w == [0x16, 0xfa, 0xff]) {
        let m = decode_service_data(&b[i + 3..]);
        if !m.is_empty() {
            return m;
        }
    }
    // Wi-Fi beacon vendor element: OUI FA:0B:BC, type 0x0D, counter, message pack.
    if let Some(i) = b.windows(4).position(|w| w == [0xfa, 0x0b, 0xbc, 0x0d]) {
        let m = decode(b.get(i + 5..).unwrap_or(&[]));
        if !m.is_empty() {
            return m;
        }
    }
    decode(b)
}

pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    let s: String = s.chars().filter(|c| !c.is_whitespace() && *c != ':').collect();
    let s = s.strip_prefix("0x").unwrap_or(&s);
    if !s.len().is_multiple_of(2) || s.is_empty() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Builds messages the way a transmitter would, to test the decoder against.
    pub fn basic_id(id_type: u8, ua_type: u8, id: &str) -> [u8; 25] {
        let mut m = [0u8; 25];
        m[0] = 0x02;
        m[1] = (id_type << 4) | ua_type;
        m[2..2 + id.len()].copy_from_slice(id.as_bytes());
        m
    }

    pub fn location(lat: f64, lon: f64, geo_alt_m: f64, height_m: f64, dir: f64, speed: f64, vs: f64) -> [u8; 25] {
        let mut m = [0u8; 25];
        m[0] = 0x12;
        let ew = dir >= 180.0;
        let (sv, mult) = if speed <= 63.75 { ((speed / 0.25).round() as u8, false) } else { (((speed - 63.75) / 0.75).round() as u8, true) };
        m[1] = (2 << 4) | 0x04 | (ew as u8) << 1 | mult as u8;
        m[2] = (if ew { dir - 180.0 } else { dir }) as u8;
        m[3] = sv;
        m[4] = (vs / 0.5).round() as i8 as u8;
        m[5..9].copy_from_slice(&((lat * 1e7).round() as i32).to_le_bytes());
        m[9..13].copy_from_slice(&((lon * 1e7).round() as i32).to_le_bytes());
        let a = |v: f64| (((v + 1000.0) / 0.5).round() as u16).to_le_bytes();
        m[13..15].copy_from_slice(&a(geo_alt_m - 5.0));
        m[15..17].copy_from_slice(&a(geo_alt_m));
        m[17..19].copy_from_slice(&a(height_m));
        m[21..23].copy_from_slice(&1234u16.to_le_bytes());
        m
    }

    pub fn system(op_lat: f64, op_lon: f64) -> [u8; 25] {
        let mut m = [0u8; 25];
        m[0] = 0x42;
        m[1] = 0x01 | (1 << 2);
        m[2..6].copy_from_slice(&((op_lat * 1e7).round() as i32).to_le_bytes());
        m[6..10].copy_from_slice(&((op_lon * 1e7).round() as i32).to_le_bytes());
        m[10..12].copy_from_slice(&1u16.to_le_bytes());
        m[17] = 0x02;
        m[20..24].copy_from_slice(&250_000_000u32.to_le_bytes());
        m
    }

    pub fn operator_id(id: &str) -> [u8; 25] {
        let mut m = [0u8; 25];
        m[0] = 0x52;
        m[2..2 + id.len()].copy_from_slice(id.as_bytes());
        m
    }

    pub fn pack(msgs: &[[u8; 25]]) -> Vec<u8> {
        let mut v = vec![0xf2, 25, msgs.len() as u8];
        for m in msgs {
            v.extend_from_slice(m);
        }
        v
    }

    #[test]
    fn decodes_basic_id() {
        let m = decode(&basic_id(1, 2, "1581F5FKD229400XXXXX"));
        assert_eq!(m, vec![Message::BasicId(BasicId { id_type: 1, ua_type: 2, id: "1581F5FKD229400XXXXX".into() })]);
    }

    #[test]
    fn decodes_location_both_halves_of_the_compass_and_fast_speeds() {
        let Message::Location(l) = &decode(&location(38.8339, -104.8214, 1950.5, 120.0, 271.0, 12.25, -1.5))[0] else { panic!() };
        assert!((l.lat - 38.8339).abs() < 1e-6 && (l.lon + 104.8214).abs() < 1e-6);
        assert_eq!(l.direction, Some(271.0));
        assert_eq!(l.speed, Some(12.25));
        assert_eq!(l.vspeed, Some(-1.5));
        assert_eq!(l.alt_geo, Some(1950.5));
        assert_eq!(l.height, Some(120.0));
        assert!(l.height_agl);
        assert_eq!(l.status, 2);
        assert_eq!(l.tenths, Some(1234));
        let Message::Location(f) = &decode(&location(1.0, 1.0, 100.0, 10.0, 15.0, 70.5, 0.0))[0] else { panic!() };
        assert_eq!(f.direction, Some(15.0));
        assert!((f.speed.unwrap() - 70.5).abs() < 0.4, "{:?}", f.speed);
    }

    #[test]
    fn unknowns_stay_unknown() {
        let mut m = location(1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0);
        m[2] = 181; // 361 degrees with the east-west bit
        m[1] |= 0x02;
        m[3] = 255;
        m[4] = 63;
        m[13..19].fill(0);
        let Message::Location(l) = &decode(&m)[0] else { panic!() };
        assert_eq!((l.direction, l.speed, l.vspeed, l.alt_geo, l.alt_baro, l.height), (None, None, None, None, None, None));
    }

    #[test]
    fn decodes_system_and_operator() {
        let Message::System(s) = &decode(&system(38.83, -104.82))[0] else { panic!() };
        assert_eq!(s.op_loc_type, 1);
        assert!((s.op_lat - 38.83).abs() < 1e-6);
        assert_eq!(s.eu_class, Some(2));
        assert_eq!(s.timestamp, Some(EPOCH_2019 + 250_000_000.0));
        assert_eq!(decode(&operator_id("FIN87astrdge12k8")), vec![Message::OperatorId { id_type: 0, id: "FIN87astrdge12k8".into() }]);
    }

    #[test]
    fn packs_and_transports() {
        let p = pack(&[basic_id(1, 2, "SN1"), location(10.0, 20.0, 50.0, 30.0, 90.0, 5.0, 0.0), system(10.001, 20.001)]);
        let mut u = Uas::default();
        for m in decode(&p) {
            u.apply(m);
        }
        assert_eq!(u.best_id().map(|b| b.id.as_str()), Some("SN1"));
        assert_eq!(u.ua_type(), 2);
        assert!(u.location.is_some() && u.system.is_some());
        // Bluetooth 4: one message per advertisement, behind the app code and a counter.
        let mut sd = vec![APP_CODE, 7];
        sd.extend_from_slice(&basic_id(1, 2, "SN2"));
        assert_eq!(decode_service_data(&sd).len(), 1);
        // A whole advertisement: flags, then the service data structure.
        let mut adv = vec![0x02, 0x01, 0x06, 30, 0x16, 0xfa, 0xff, APP_CODE, 1];
        adv.extend_from_slice(&basic_id(1, 2, "SN3"));
        assert!(matches!(&decode_any(&adv)[0], Message::BasicId(b) if b.id == "SN3"));
        // A Wi-Fi beacon's vendor element.
        let mut ie = vec![0xdd, 0x50, 0xfa, 0x0b, 0xbc, 0x0d, 3];
        ie.extend_from_slice(&p);
        assert_eq!(decode_any(&ie).len(), 3);
        assert_eq!(from_hex("0A ff:10"), Some(vec![10, 255, 16]));
        assert_eq!(from_hex("abc"), None);
        assert!(decode(&[0u8; 10]).is_empty());
    }
}
