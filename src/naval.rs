//! Which AIS vessels are military, and whose. AIS has a ship type for "military operations"
//! (35), which many navies use, and most navies put a hull prefix in the name (USS, HMCS, FGS…).
//! Either one counts. The flag comes from the first digits of the MMSI (the MID).

use crate::milinfo::Role;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Naval {
    pub role: Role,
    /// The service, when the name says ("US COAST GUARD").
    pub service: Option<&'static str>,
}

struct Prefix {
    p: &'static str,
    role: Role,
    service: &'static str,
    /// The prefix only counts for ships flagged here (empty: any flag). Short prefixes that are
    /// also ordinary words or initials need this.
    mids: &'static [u16],
}

const US: &[u16] = &[303, 338, 366, 367, 368, 369];
const GB: &[u16] = &[232, 233, 234, 235];
const NO: &[u16] = &[257, 258, 259];
const SE: &[u16] = &[265, 266];
const FR: &[u16] = &[226, 227, 228];
const IT: &[u16] = &[247];
const GR: &[u16] = &[237, 239, 240, 241];
const JP: &[u16] = &[431, 432];
const SG: &[u16] = &[563, 564, 565, 566];

const PREFIXES: &[Prefix] = &[
    Prefix { p: "USS", role: Role::Warship, service: "US NAVY", mids: &[] },
    Prefix { p: "USNS", role: Role::Auxiliary, service: "MILITARY SEALIFT COMMAND", mids: &[] },
    Prefix { p: "USCGC", role: Role::CoastGuard, service: "US COAST GUARD", mids: &[] },
    Prefix { p: "USCG", role: Role::CoastGuard, service: "US COAST GUARD", mids: &[] },
    Prefix { p: "US COAST GUARD", role: Role::CoastGuard, service: "US COAST GUARD", mids: US },
    // The Coast Guard's own AIS guide has cutters broadcast "CG <NAME>" ("CG POLAR STAR").
    Prefix { p: "CG", role: Role::CoastGuard, service: "US COAST GUARD", mids: US },
    Prefix { p: "CGC", role: Role::CoastGuard, service: "US COAST GUARD", mids: US },
    Prefix { p: "COAST GUARD", role: Role::CoastGuard, service: "US COAST GUARD", mids: US },
    Prefix { p: "US NAVY", role: Role::Warship, service: "US NAVY", mids: US },
    Prefix { p: "USN", role: Role::Warship, service: "US NAVY", mids: US },
    // Pre-commissioning units: new ships on trials before they're commissioned ("PCU ...").
    Prefix { p: "PCU", role: Role::Warship, service: "US NAVY", mids: US },
    Prefix { p: "USAV", role: Role::Auxiliary, service: "US ARMY", mids: &[] },
    Prefix { p: "US ARMY", role: Role::Auxiliary, service: "US ARMY", mids: US },
    // What US Navy ships often call themselves when they'd rather not say ("U.S. GOV VESSEL").
    Prefix { p: "U S GOV VESSEL", role: Role::Vessel, service: "US GOVERNMENT", mids: US },
    Prefix { p: "US GOV VESSEL", role: Role::Vessel, service: "US GOVERNMENT", mids: US },
    Prefix { p: "HMCS", role: Role::Warship, service: "ROYAL CANADIAN NAVY", mids: &[] },
    Prefix { p: "NCSM", role: Role::Warship, service: "ROYAL CANADIAN NAVY", mids: &[] },
    Prefix { p: "CFAV", role: Role::Auxiliary, service: "CANADIAN FORCES AUXILIARY", mids: &[] },
    // Part of National Defence since September 2025 (still a civilian agency).
    Prefix { p: "CCGS", role: Role::CoastGuard, service: "CANADIAN COAST GUARD", mids: &[] },
    Prefix { p: "NGCC", role: Role::CoastGuard, service: "CANADIAN COAST GUARD", mids: &[] },
    Prefix { p: "HMS", role: Role::Warship, service: "SWEDISH NAVY", mids: SE },
    Prefix { p: "HMS", role: Role::Warship, service: "ROYAL NAVY", mids: &[] },
    Prefix { p: "RFA", role: Role::Auxiliary, service: "ROYAL FLEET AUXILIARY", mids: GB },
    Prefix { p: "HMAS", role: Role::Warship, service: "ROYAL AUSTRALIAN NAVY", mids: &[] },
    Prefix { p: "ADV", role: Role::Auxiliary, service: "AUSTRALIAN DEFENCE", mids: &[503] },
    Prefix { p: "HMNZS", role: Role::Warship, service: "ROYAL NEW ZEALAND NAVY", mids: &[] },
    Prefix { p: "HNLMS", role: Role::Warship, service: "ROYAL NETHERLANDS NAVY", mids: &[] },
    Prefix { p: "ZR MS", role: Role::Warship, service: "ROYAL NETHERLANDS NAVY", mids: &[] },
    Prefix { p: "HR MS", role: Role::Warship, service: "ROYAL NETHERLANDS NAVY", mids: &[] },
    Prefix { p: "HNOMS", role: Role::Warship, service: "ROYAL NORWEGIAN NAVY", mids: &[] },
    Prefix { p: "KNM", role: Role::Warship, service: "ROYAL NORWEGIAN NAVY", mids: NO },
    Prefix { p: "KV", role: Role::CoastGuard, service: "NORWEGIAN COAST GUARD", mids: NO },
    Prefix { p: "HDMS", role: Role::Warship, service: "ROYAL DANISH NAVY", mids: &[] },
    Prefix { p: "MHV", role: Role::Warship, service: "DANISH NAVAL HOME GUARD", mids: &[219, 220] },
    Prefix { p: "LE", role: Role::Warship, service: "IRISH NAVAL SERVICE", mids: &[250] },
    Prefix { p: "HSWMS", role: Role::Warship, service: "SWEDISH NAVY", mids: &[] },
    Prefix { p: "FGS", role: Role::Warship, service: "GERMAN NAVY", mids: &[] },
    Prefix { p: "FS", role: Role::Warship, service: "FRENCH NAVY", mids: FR },
    Prefix { p: "ITS", role: Role::Warship, service: "ITALIAN NAVY", mids: IT },
    Prefix { p: "NAVE", role: Role::Warship, service: "ITALIAN NAVY", mids: IT },
    Prefix { p: "ESPS", role: Role::Warship, service: "SPANISH NAVY", mids: &[] },
    Prefix { p: "NRP", role: Role::Warship, service: "PORTUGUESE NAVY", mids: &[] },
    Prefix { p: "TCG", role: Role::Warship, service: "TURKISH NAVY", mids: &[] },
    Prefix { p: "ORP", role: Role::Warship, service: "POLISH NAVY", mids: &[] },
    Prefix { p: "BNS", role: Role::Warship, service: "BELGIAN NAVY", mids: &[205] },
    Prefix { p: "BNS", role: Role::Warship, service: "BANGLADESH NAVY", mids: &[405] },
    Prefix { p: "EML", role: Role::Warship, service: "ESTONIAN NAVY", mids: &[276] },
    Prefix { p: "LVNS", role: Role::Warship, service: "LATVIAN NAVY", mids: &[] },
    Prefix { p: "FNS", role: Role::Warship, service: "FINNISH NAVY", mids: &[230] },
    Prefix { p: "HS", role: Role::Warship, service: "HELLENIC NAVY", mids: GR },
    Prefix { p: "ROKS", role: Role::Warship, service: "ROK NAVY", mids: &[] },
    Prefix { p: "ROCS", role: Role::Warship, service: "ROC NAVY", mids: &[] },
    Prefix { p: "JS", role: Role::Warship, service: "JAPAN MARITIME SDF", mids: JP },
    Prefix { p: "INS", role: Role::Warship, service: "INDIAN NAVY", mids: &[419] },
    Prefix { p: "INS", role: Role::Warship, service: "ISRAELI NAVY", mids: &[428] },
    Prefix { p: "PNS", role: Role::Warship, service: "PAKISTAN NAVY", mids: &[463] },
    Prefix { p: "RSS", role: Role::Warship, service: "REPUBLIC OF SINGAPORE NAVY", mids: SG },
    Prefix { p: "KD", role: Role::Warship, service: "ROYAL MALAYSIAN NAVY", mids: &[533] },
    Prefix { p: "KRI", role: Role::Warship, service: "INDONESIAN NAVY", mids: &[] },
    Prefix { p: "BRP", role: Role::Warship, service: "PHILIPPINE NAVY", mids: &[] },
    Prefix { p: "HTMS", role: Role::Warship, service: "ROYAL THAI NAVY", mids: &[] },
    Prefix { p: "ARA", role: Role::Warship, service: "ARGENTINE NAVY", mids: &[701] },
    Prefix { p: "BAP", role: Role::Warship, service: "PERUVIAN NAVY", mids: &[760] },
    Prefix { p: "ARC", role: Role::Warship, service: "COLOMBIAN NAVY", mids: &[730] },
    Prefix { p: "ARM", role: Role::Warship, service: "MEXICAN NAVY", mids: &[345] },
    Prefix { p: "ROU", role: Role::Warship, service: "URUGUAYAN NAVY", mids: &[770] },
    Prefix { p: "SAS", role: Role::Warship, service: "SOUTH AFRICAN NAVY", mids: &[601] },
];

/// Upper case, dots as spaces, runs of spaces squeezed: "Zr.Ms. Tromp" -> "ZR MS TROMP".
pub fn normalize_name(name: &str) -> String {
    let up: String = name.chars().map(|c| if c == '.' || c == '@' || c == '_' { ' ' } else { c.to_ascii_uppercase() }).collect();
    up.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The MID (flag) part of an MMSI.
pub fn mid(mmsi: u32) -> Option<u16> {
    let s = format!("{mmsi:09}");
    let b = s.as_bytes();
    if s.len() != 9 {
        return None;
    }
    let at = match b[0] {
        b'2'..=b'7' => 0,
        b'8' => 1,
        b'1' if s.starts_with("111") => 3,
        b'9' if s.starts_with("98") || s.starts_with("99") => 2,
        b'0' if s.starts_with("00") => 2,
        b'0' => 1,
        _ => return None,
    };
    s.get(at..at + 3)?.parse().ok()
}

/// The name without its hull prefix, for tight spaces where the role already says navy or
/// coast guard: "USCGC TAHOMA" -> "TAHOMA". Names that are nothing but a prefix stay whole, and
/// so do prefixes under the wrong flag ("LE TRIOMPHANT" is French, not Irish).
pub fn short_name(name: &str, mmsi: u32) -> String {
    let n = normalize_name(name);
    let flag = mid(mmsi);
    for p in PREFIXES {
        if let Some(rest) = n.strip_prefix(p.p).and_then(|r| r.strip_prefix(' '))
            && !rest.is_empty()
            && (p.mids.is_empty() || flag.is_some_and(|m| p.mids.contains(&m)))
        {
            return rest.to_string();
        }
    }
    n
}

/// Ship types that rule out a hull prefix being one: fishing, sailing, pleasure and passenger.
fn civilian_type(t: u8) -> bool {
    matches!(t, 30 | 36 | 37 | 60..=69)
}

/// Is this vessel military, and what kind? `None` for everything else.
pub fn classify(name: Option<&str>, ship_type: Option<u8>, mmsi: u32) -> Option<Naval> {
    let flag = mid(mmsi);
    let n = name.map(normalize_name).unwrap_or_default();
    let civilian = ship_type.is_some_and(civilian_type);
    if !n.is_empty() && !civilian {
        for p in PREFIXES {
            let starts = n == p.p || (n.starts_with(p.p) && n.as_bytes().get(p.p.len()) == Some(&b' '));
            if starts && (p.mids.is_empty() || flag.is_some_and(|m| p.mids.contains(&m))) {
                return Some(Naval { role: p.role, service: Some(p.service) });
            }
        }
        let words: Vec<&str> = n.split(' ').collect();
        // "GERMAN WARSHIP F261", "NATO WARSHIP"; "SP NAVY P-45" (but not "SPIRIT OF NAVY PIER").
        if words.contains(&"WARSHIP") || words.iter().take(2).any(|w| *w == "NAVY") {
            return Some(Naval { role: Role::Warship, service: None });
        }
        // "SWE COAST GUARD 031".
        if words.windows(2).any(|w| w == ["COAST", "GUARD"]) {
            return Some(Naval { role: Role::CoastGuard, service: None });
        }
    }
    if ship_type == Some(35) {
        return Some(Naval { role: Role::Vessel, service: None });
    }
    None
}

/// MID -> ISO country code, for the flags navies and coast guards actually sail under.
const MIDS: &[(u16, &str)] = &[
    (201, "AL"), (203, "AT"), (204, "PT"), (205, "BE"), (206, "BY"), (207, "BG"), (209, "CY"), (210, "CY"), (211, "DE"), (212, "CY"),
    (213, "GE"), (214, "MD"), (215, "MT"), (218, "DE"), (219, "DK"), (220, "DK"), (224, "ES"), (225, "ES"), (226, "FR"), (227, "FR"),
    (228, "FR"), (229, "MT"), (230, "FI"), (231, "FO"), (232, "GB"), (233, "GB"), (234, "GB"), (235, "GB"), (236, "GI"), (237, "GR"),
    (238, "HR"), (239, "GR"), (240, "GR"), (241, "GR"), (242, "MA"), (243, "HU"), (244, "NL"), (245, "NL"), (246, "NL"), (247, "IT"),
    (248, "MT"), (249, "MT"), (250, "IE"), (251, "IS"), (253, "LU"), (254, "MC"), (255, "PT"), (256, "MT"), (257, "NO"), (258, "NO"),
    (259, "NO"), (261, "PL"), (262, "ME"), (263, "PT"), (264, "RO"), (265, "SE"), (266, "SE"), (267, "SK"), (269, "CH"), (270, "CZ"),
    (271, "TR"), (272, "UA"), (273, "RU"), (274, "MK"), (275, "LV"), (276, "EE"), (277, "LT"), (278, "SI"), (279, "RS"), (303, "US"),
    (308, "BS"), (309, "BS"), (310, "BM"), (311, "BS"), (312, "BZ"), (314, "BB"), (316, "CA"), (319, "KY"), (321, "CR"), (323, "CU"),
    (327, "DO"), (331, "GL"), (332, "GT"), (334, "HN"), (336, "HT"), (338, "US"), (339, "JM"), (345, "MX"), (350, "NI"), (351, "PA"),
    (352, "PA"), (353, "PA"), (354, "PA"), (355, "PA"), (356, "PA"), (357, "PA"), (358, "PR"), (359, "SV"), (362, "TT"), (366, "US"),
    (367, "US"), (368, "US"), (369, "US"), (370, "PA"), (371, "PA"), (372, "PA"), (373, "PA"), (374, "PA"), (403, "SA"), (405, "BD"),
    (408, "BH"), (412, "CN"), (413, "CN"), (414, "CN"), (416, "TW"), (417, "LK"), (419, "IN"), (422, "IR"), (423, "AZ"), (425, "IQ"),
    (428, "IL"), (431, "JP"), (432, "JP"), (436, "KZ"), (438, "JO"), (440, "KR"), (441, "KR"), (445, "KP"), (447, "KW"), (450, "LB"),
    (461, "OM"), (463, "PK"), (466, "QA"), (468, "SY"), (470, "AE"), (471, "AE"), (473, "YE"), (475, "YE"), (477, "HK"), (503, "AU"),
    (506, "MM"), (508, "BN"), (512, "NZ"), (514, "KH"), (515, "KH"), (520, "FJ"), (525, "ID"), (533, "MY"), (548, "PH"), (553, "PG"),
    (563, "SG"), (564, "SG"), (565, "SG"), (566, "SG"), (567, "TH"), (574, "VN"), (601, "ZA"), (603, "AO"), (605, "DZ"), (619, "CI"),
    (622, "EG"), (624, "ET"), (627, "GH"), (634, "KE"), (636, "LR"), (637, "LR"), (642, "LY"), (645, "MU"), (650, "MZ"), (657, "NG"),
    (659, "NA"), (663, "SN"), (664, "SC"), (672, "TN"), (674, "TZ"), (677, "TZ"), (701, "AR"), (710, "BR"), (720, "BO"), (725, "CL"),
    (730, "CO"), (735, "EC"), (740, "FK"), (750, "GY"), (755, "PY"), (760, "PE"), (765, "SR"), (770, "UY"), (775, "VE"),
];

pub fn country_of_mmsi(mmsi: u32) -> Option<&'static str> {
    let m = mid(mmsi)?;
    MIDS.iter().find(|(k, _)| *k == m).map(|(_, c)| *c)
}

/// The AIS ship-type number in words.
pub fn type_text(t: u8) -> &'static str {
    match t {
        0 => "TYPE NOT GIVEN",
        20..=29 => "WING IN GROUND",
        30 => "FISHING",
        31 | 32 => "TOWING",
        33 => "DREDGING / UNDERWATER OPS",
        34 => "DIVING OPS",
        35 => "MILITARY OPS",
        36 => "SAILING",
        37 => "PLEASURE CRAFT",
        40..=49 => "HIGH-SPEED CRAFT",
        50 => "PILOT",
        51 => "SEARCH AND RESCUE",
        52 => "TUG",
        53 => "PORT TENDER",
        54 => "ANTI-POLLUTION",
        55 => "LAW ENFORCEMENT",
        58 => "MEDICAL TRANSPORT",
        59 => "NONCOMBATANT",
        60..=69 => "PASSENGER",
        70..=79 => "CARGO",
        80..=89 => "TANKER",
        _ => "OTHER",
    }
}

/// Navigational status in words, when the ship gave one.
pub fn nav_status_text(s: u8) -> Option<&'static str> {
    Some(match s {
        0 => "UNDER WAY",
        1 => "AT ANCHOR",
        2 => "NOT UNDER COMMAND",
        3 => "RESTRICTED MANOEUVRABILITY",
        4 => "CONSTRAINED BY DRAUGHT",
        5 => "MOORED",
        6 => "AGROUND",
        7 => "FISHING",
        8 => "UNDER WAY SAILING",
        11 => "TOWING ASTERN",
        12 => "PUSHING AHEAD",
        14 => "AIS-SART ACTIVE",
        _ => return None,
    })
}

/// Three letters for the list's altitude column, where an aircraft would show its height.
pub fn nav_status_short(s: Option<u8>, sog: Option<f64>) -> &'static str {
    match s {
        Some(1) => "ANC",
        Some(5) => "MOR",
        Some(6) => "AGR",
        Some(2) => "NUC",
        Some(3) => "RAM",
        Some(14) => "SRT",
        _ if sog.is_some_and(|v| v >= 0.5) => "U/W",
        _ => "SEA",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hull_prefixes_name_the_service() {
        let c = |n: &str, t: Option<u8>, m: u32| classify(Some(n), t, m);
        assert_eq!(c("USS GRAVELY", None, 368926000), Some(Naval { role: Role::Warship, service: Some("US NAVY") }));
        assert_eq!(c("USCGC Escanaba", Some(55), 366999000).unwrap().role, Role::CoastGuard);
        assert_eq!(c("USNS SUPPLY", Some(70), 369970000).unwrap().role, Role::Auxiliary);
        assert_eq!(c("HMCS HALIFAX", None, 316000000).unwrap().service, Some("ROYAL CANADIAN NAVY"));
        assert_eq!(c("Zr.Ms. Tromp", None, 244000000).unwrap().service, Some("ROYAL NETHERLANDS NAVY"));
        assert_eq!(c("HMS BELOS", None, 265000000).unwrap().service, Some("SWEDISH NAVY"), "Swedish HMS by flag");
        assert_eq!(c("HMS DIAMOND", None, 235000000).unwrap().service, Some("ROYAL NAVY"));
    }

    #[test]
    fn short_prefixes_need_the_right_flag() {
        assert!(classify(Some("FS ALSACE"), None, 227000000).is_some());
        assert!(classify(Some("FS EXPRESS"), Some(70), 538000000).is_none(), "a Marshall Islands cargo ship");
        assert!(classify(Some("JS IZUMO"), None, 431000000).is_some());
        assert!(classify(Some("JS 12"), None, 211000000).is_none());
        assert!(classify(Some("USSR MEMORIES"), None, 366000000).is_none(), "the prefix must be a whole word");
    }

    #[test]
    fn type_35_and_warship_names_count_and_yachts_dont() {
        assert_eq!(classify(Some("U614"), Some(35), 230117940).unwrap().role, Role::Vessel);
        assert_eq!(classify(Some("EST WARSHIP N6741"), Some(35), 276425000).unwrap().role, Role::Warship);
        assert_eq!(classify(None, Some(35), 273000000).unwrap().role, Role::Vessel);
        assert!(classify(Some("HMS BOUNTY"), Some(37), 235000000).is_none(), "a pleasure craft");
        assert!(classify(Some("EVER GIVEN"), Some(70), 353136000).is_none());
        assert!(classify(None, None, 366000000).is_none());
    }

    #[test]
    fn flags_from_mmsi() {
        assert_eq!(mid(366999000), Some(366));
        assert_eq!(country_of_mmsi(366999000), Some("US"));
        assert_eq!(country_of_mmsi(316001234), Some("CA"));
        assert_eq!(country_of_mmsi(111232500), Some("GB"), "SAR aircraft");
        assert_eq!(country_of_mmsi(992351000), Some("GB"), "aid to navigation");
        assert_eq!(country_of_mmsi(12345), None);
    }

    #[test]
    fn short_names_drop_the_hull_prefix() {
        assert_eq!(short_name("USCGC TAHOMA", 366999000), "TAHOMA");
        assert_eq!(short_name("Zr.Ms. Tromp", 244000000), "TROMP");
        assert_eq!(short_name("GREY 77", 338000000), "GREY 77");
        assert_eq!(short_name("USS", 368000000), "USS");
        assert_eq!(short_name("CG POLAR STAR", 367255000), "POLAR STAR");
        assert_eq!(short_name("LE JAMES JOYCE", 250003146), "JAMES JOYCE");
        assert_eq!(short_name("LE TRIOMPHANT", 227000000), "LE TRIOMPHANT", "a French name, not the Irish prefix");
    }

    #[test]
    fn names_heard_on_aisstream() {
        // Broadcast names and flags from a capture of the live feed (November 2026).
        let c = |n: &str, t: Option<u8>, m: u32| classify(Some(n), t, m);
        let cg = |n: &str, t: Option<u8>, m: u32| c(n, t, m).map(|x| (x.role, x.service));
        assert_eq!(cg("CG POLAR STAR", Some(55), 367255000), Some((Role::CoastGuard, Some("US COAST GUARD"))));
        assert_eq!(cg("CG MARGARET NORVELL", Some(55), 338926405), Some((Role::CoastGuard, Some("US COAST GUARD"))));
        assert_eq!(cg("CGC BUCKTHORN", Some(99), 366999529), Some((Role::CoastGuard, Some("US COAST GUARD"))));
        assert_eq!(cg("CCGS ATLANTIC RAVEN", None, 316014070), Some((Role::CoastGuard, Some("CANADIAN COAST GUARD"))));
        assert_eq!(cg("U.S. GOV VESSEL", None, 303829122), Some((Role::Vessel, Some("US GOVERNMENT"))));
        assert_eq!(cg("PCU JOHN BASILONE", None, 368000000), Some((Role::Warship, Some("US NAVY"))));
        assert_eq!(cg("LE JAMES JOYCE", Some(35), 250003146), Some((Role::Warship, Some("IRISH NAVAL SERVICE"))));
        assert_eq!(cg("MHV 815 KUREREN", Some(35), 219000551), Some((Role::Warship, Some("DANISH NAVAL HOME GUARD"))));
        assert_eq!(cg("SP NAVY P-45", None, 224062000), Some((Role::Warship, None)));
        assert_eq!(cg("NATO WARSHIP", None, 220191000), Some((Role::Warship, None)));
        assert_eq!(cg("SWE COAST GUARD 031", None, 266333000), Some((Role::CoastGuard, None)));
        // Look-alikes that aren't.
        assert!(c("CG FORCE 1", None, 235000000).is_none(), "CG only means the Coast Guard under a US flag");
        assert!(c("SPIRIT OF NAVY PIER", None, 367350360).is_none(), "a Chicago tour boat");
        assert!(c("ALGOMA GUARDIAN", Some(70), 316018031).is_none());
        assert!(c("ARMADA 78 03", Some(70), 563175900).is_none(), "a cargo line, not a navy");
        assert!(c("LE HERVE", None, 316038757).is_none(), "LE is only Irish");
    }

    #[test]
    fn words_for_codes() {
        assert_eq!(type_text(35), "MILITARY OPS");
        assert_eq!(nav_status_text(5), Some("MOORED"));
        assert_eq!(nav_status_text(15), None);
        assert_eq!(nav_status_short(Some(0), Some(12.0)), "U/W");
        assert_eq!(nav_status_short(Some(1), Some(0.1)), "ANC");
        assert_eq!(nav_status_short(None, None), "SEA");
    }
}
