//! What a military contact probably is: its role from the ICAO type designator (or the feed's
//! description and emitter category), and the country its 24-bit address was allocated to.
//! Ships get their roles in `naval`.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Role {
    Fighter,
    Bomber,
    Tanker,
    Transport,
    Isr,
    Helo,
    Trainer,
    Uav,
    Utility,
    Unknown,
    Warship,
    CoastGuard,
    Auxiliary,
    Vessel,
    /// A civilian drone heard over Remote ID.
    Drone,
}

impl Role {
    pub const ALL: [Role; 15] = [
        Role::Fighter,
        Role::Bomber,
        Role::Tanker,
        Role::Transport,
        Role::Isr,
        Role::Helo,
        Role::Trainer,
        Role::Uav,
        Role::Utility,
        Role::Unknown,
        Role::Warship,
        Role::CoastGuard,
        Role::Auxiliary,
        Role::Vessel,
        Role::Drone,
    ];

    pub fn is_sea(self) -> bool {
        matches!(self, Role::Warship | Role::CoastGuard | Role::Auxiliary | Role::Vessel)
    }

    pub fn symbol(self) -> char {
        match self {
            Role::Fighter => '◆',
            Role::Bomber => '▼',
            Role::Tanker => '◈',
            Role::Transport => '■',
            Role::Isr => '◉',
            Role::Helo => '╋',
            Role::Trainer => '◇',
            Role::Uav => '▽',
            Role::Utility => '●',
            Role::Unknown => '○',
            Role::Warship => '◪',
            Role::CoastGuard => '◩',
            Role::Auxiliary => '◨',
            Role::Vessel => '◫',
            Role::Drone => '◊',
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Role::Fighter => "FTR",
            Role::Bomber => "BMR",
            Role::Tanker => "TKR",
            Role::Transport => "TPT",
            Role::Isr => "ISR",
            Role::Helo => "HEL",
            Role::Trainer => "TRN",
            Role::Uav => "UAV",
            Role::Utility => "UTL",
            Role::Unknown => "MIL",
            Role::Warship => "NAV",
            Role::CoastGuard => "CGD",
            Role::Auxiliary => "AUX",
            Role::Vessel => "VSL",
            Role::Drone => "UAS",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Role::Fighter => "FIGHTER / ATTACK",
            Role::Bomber => "BOMBER",
            Role::Tanker => "TANKER",
            Role::Transport => "TRANSPORT",
            Role::Isr => "ISR / AEW / PATROL",
            Role::Helo => "ROTARY / TILTROTOR",
            Role::Trainer => "TRAINER",
            Role::Uav => "UNCREWED",
            Role::Utility => "UTILITY / VIP",
            Role::Unknown => "MILITARY",
            Role::Warship => "NAVAL VESSEL",
            Role::CoastGuard => "COAST GUARD",
            Role::Auxiliary => "NAVAL AUXILIARY",
            Role::Vessel => "MILITARY VESSEL",
            Role::Drone => "CIVIL DRONE",
        }
    }
}

use Role::*;

/// ICAO type designator -> (role, common military name).
const TYPES: &[(&str, Role, &str)] = &[
    // Fighters and attack
    ("F16", Fighter, "F-16 Fighting Falcon"),
    ("F15", Fighter, "F-15 Eagle"),
    ("F15E", Fighter, "F-15E Strike Eagle"),
    ("F18", Fighter, "F/A-18 Hornet"),
    ("F18H", Fighter, "F/A-18 Hornet"),
    ("F18S", Fighter, "F/A-18E/F Super Hornet"),
    ("F22", Fighter, "F-22 Raptor"),
    ("F35", Fighter, "F-35 Lightning II"),
    ("F5", Fighter, "F-5 Tiger II"),
    ("F4", Fighter, "F-4 Phantom II"),
    ("A10", Fighter, "A-10 Thunderbolt II"),
    ("AV8B", Fighter, "AV-8B Harrier II"),
    ("EUFI", Fighter, "Eurofighter Typhoon"),
    ("RFAL", Fighter, "Rafale"),
    ("TOR", Fighter, "Tornado"),
    ("MIR2", Fighter, "Mirage 2000"),
    ("SU27", Fighter, "Su-27 Flanker"),
    ("SU30", Fighter, "Su-30 Flanker"),
    ("MG29", Fighter, "MiG-29 Fulcrum"),
    // Bombers
    ("B52", Bomber, "B-52H Stratofortress"),
    ("B1", Bomber, "B-1B Lancer"),
    ("B2", Bomber, "B-2 Spirit"),
    // Tankers
    ("K35R", Tanker, "KC-135R Stratotanker"),
    ("K35E", Tanker, "KC-135E Stratotanker"),
    ("KC46", Tanker, "KC-46 Pegasus"),
    ("KC10", Tanker, "KC-10 Extender"),
    ("A332", Tanker, "A330 MRTT"),
    ("B762", Tanker, "KC-767 / E-767"),
    // Transports
    ("C17", Transport, "C-17 Globemaster III"),
    ("C5", Transport, "C-5 Galaxy"),
    ("C5M", Transport, "C-5M Super Galaxy"),
    ("C130", Transport, "C-130 Hercules"),
    ("C30J", Transport, "C-130J Super Hercules"),
    ("A400", Transport, "A400M Atlas"),
    ("C295", Transport, "C-295"),
    ("CN35", Transport, "CN-235"),
    ("C27J", Transport, "C-27J Spartan"),
    ("C160", Transport, "C-160 Transall"),
    ("C212", Transport, "C-212 Aviocar"),
    ("AN12", Transport, "An-12 Cub"),
    ("AN26", Transport, "An-26 Curl"),
    ("AN32", Transport, "An-32 Cline"),
    ("A124", Transport, "An-124 Ruslan"),
    ("IL76", Transport, "Il-76 Candid"),
    ("E390", Transport, "C-390 Millennium"),
    ("L410", Transport, "L-410 Turbolet"),
    ("AN28", Transport, "An-28 / M28"),
    ("B737", Transport, "C-40 / B737"),
    ("B738", Transport, "B737-800"),
    ("B752", Transport, "C-32 / B757"),
    ("A310", Transport, "A310 MRTT / CC-150"),
    ("D228", Transport, "Do 228"),
    ("DHC6", Transport, "DHC-6 Twin Otter"),
    ("AT76", Transport, "ATR 72"),
    // ISR, AEW, patrol, C2
    ("E3TF", Isr, "E-3 Sentry AWACS"),
    ("E3CF", Isr, "E-3 Sentry AWACS"),
    ("E6", Isr, "E-6B Mercury"),
    ("E2", Isr, "E-2 Hawkeye"),
    ("E737", Isr, "E-7 Wedgetail"),
    ("E8", Isr, "E-8 JSTARS"),
    ("R135", Isr, "RC-135"),
    ("P8", Isr, "P-8 Poseidon"),
    ("P3", Isr, "P-3 Orion"),
    ("P1", Isr, "Kawasaki P-1"),
    ("U2", Isr, "U-2 Dragon Lady"),
    ("B742", Isr, "E-4B / VC-25A"),
    ("GLEX", Isr, "Global Express (E-11A / Sentinel)"),
    ("DH8C", Isr, "Dash 8-300 (patrol)"),
    ("DH8D", Isr, "Dash 8-400"),
    ("SW4", Isr, "Metro / C-26"),
    // Rotary and tiltrotor
    ("H60", Helo, "H-60 Black Hawk / Seahawk"),
    ("S70", Helo, "S-70 Black Hawk"),
    ("H47", Helo, "CH-47 Chinook"),
    ("H64", Helo, "AH-64 Apache"),
    ("H53", Helo, "CH-53 Sea Stallion"),
    ("H53S", Helo, "CH-53E Super Stallion"),
    ("UH1", Helo, "UH-1 Iroquois"),
    ("UH1Y", Helo, "UH-1Y Venom"),
    ("H1", Helo, "H-1"),
    ("V22", Helo, "V-22 Osprey"),
    ("EC35", Helo, "H135"),
    ("EC45", Helo, "H145 / UH-72 Lakota"),
    ("A109", Helo, "AW109"),
    ("A139", Helo, "AW139"),
    ("A169", Helo, "AW169"),
    ("A149", Helo, "AW149"),
    ("EH10", Helo, "AW101 Merlin"),
    ("NH90", Helo, "NH90"),
    ("LYNX", Helo, "Lynx / Wildcat"),
    ("GAZL", Helo, "Gazelle"),
    ("PUMA", Helo, "Puma"),
    ("AS32", Helo, "Super Puma / Cougar"),
    ("AS65", Helo, "MH-65 Dolphin"),
    ("AS50", Helo, "Écureuil"),
    ("B06", Helo, "Bell 206 / TH-67"),
    ("B412", Helo, "Bell 412 / Griffon"),
    ("S61", Helo, "Sea King"),
    ("S92", Helo, "S-92 / VH-92"),
    ("MI8", Helo, "Mi-8/17 Hip"),
    ("MI24", Helo, "Mi-24 Hind"),
    ("TIGR", Helo, "Tiger"),
    ("TH73", Helo, "TH-73 Thrasher"),
    // Trainers
    ("T38", Trainer, "T-38 Talon"),
    ("TEX2", Trainer, "T-6 Texan II"),
    ("T45", Trainer, "T-45 Goshawk"),
    ("HAWK", Trainer, "Hawk"),
    ("PC21", Trainer, "PC-21"),
    ("PC9", Trainer, "PC-9"),
    ("PC7", Trainer, "PC-7"),
    ("G115", Trainer, "Grob G 115"),
    ("G12T", Trainer, "Grob G 120TP"),
    ("G120", Trainer, "Grob G 120"),
    ("F260", Trainer, "SF.260"),
    ("M339", Trainer, "MB-339"),
    ("M346", Trainer, "M-346 Master"),
    ("L39", Trainer, "L-39 Albatros"),
    ("PZ3T", Trainer, "PZL-130 Orlik"),
    ("MF17", Trainer, "MFI-17 Mushshak"),
    ("TUCA", Trainer, "Tucano"),
    ("SR20", Trainer, "T-53 / SR20"),
    ("T50", Trainer, "T-50 Golden Eagle"),
    ("ALPH", Trainer, "Alpha Jet"),
    // Utility, liaison and VIP
    ("GLF4", Utility, "C-20 / Gulfstream IV"),
    ("GLF5", Utility, "C-37A / Gulfstream V"),
    ("GLF6", Utility, "C-37B / Gulfstream 550"),
    ("GL5T", Utility, "Global 5000"),
    ("CL60", Utility, "Challenger 600"),
    ("F900", Utility, "Falcon 900"),
    ("FA7X", Utility, "Falcon 7X"),
    ("FA8X", Utility, "Falcon 8X"),
    ("C560", Utility, "UC-35 / Citation"),
    ("C680", Utility, "Citation Sovereign"),
    ("LJ35", Utility, "C-21 / Learjet 35"),
    ("BE20", Utility, "C-12 Huron"),
    ("B350", Utility, "King Air 350 / MC-12"),
    ("PC12", Utility, "U-28 / PC-12"),
    ("PC24", Utility, "PC-24"),
    ("TBM7", Utility, "TBM 700"),
    ("TBM8", Utility, "TBM 850"),
    ("TBM9", Utility, "TBM 900"),
    ("E50P", Utility, "Phenom 100"),
    ("E55P", Utility, "Phenom 300"),
    ("A319", Utility, "A319 (VIP)"),
    ("A320", Utility, "A320"),
    ("A321", Utility, "A321"),
    ("A21N", Utility, "A321neo"),
    ("B748", Utility, "VC-25B / B747-8"),
    ("C208", Utility, "Caravan"),
    ("DHC2", Utility, "Beaver"),
];

#[derive(Clone, Copy, Debug)]
pub struct TypeInfo {
    pub role: Role,
    pub name: Option<&'static str>,
}

pub fn classify(icao_type: Option<&str>, desc: Option<&str>, category: Option<&str>) -> TypeInfo {
    if let Some(t) = icao_type {
        let t = t.trim().to_ascii_uppercase();
        if let Some(&(_, role, name)) = TYPES.iter().find(|(code, _, _)| *code == t) {
            return TypeInfo { role, name: Some(name) };
        }
    }
    let role = match category.map(str::trim) {
        Some("A7") => Some(Helo),
        Some("B6") => Some(Uav),
        _ => None,
    };
    if let Some(role) = role {
        return TypeInfo { role, name: None };
    }
    let d = desc.unwrap_or_default().to_ascii_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| d.contains(w));
    let role = if d.is_empty() {
        Unknown
    } else if has(&["helicopter", "copter", "rotor", "osprey"]) {
        Helo
    } else if has(&["mq-", "rq-", "uav", "drone", "reaper", "global hawk", "triton", "heron"]) {
        Uav
    } else if has(&["tanker", "kc-", "mrtt", "voyager"]) {
        Tanker
    } else if has(&["awacs", "sentry", "hawkeye", "poseidon", "orion", "rivet", "wedgetail", "jstars", "e-3", "e-6", "e-7", "rc-135", "p-8"]) {
        Isr
    } else if has(&["hercules", "globemaster", "galaxy", "atlas", "c-295", "spartan", "transall"]) {
        Transport
    } else if has(&["trainer", "texan", "talon", "goshawk", "tucano"]) {
        Trainer
    } else {
        Unknown
    };
    TypeInfo { role, name: None }
}

/// ICAO 24-bit address blocks -> ISO country code. Only well-established allocations.
const BLOCKS: &[(u32, u32, &str)] = &[
    (0x008000, 0x00FFFF, "ZA"),
    (0x010000, 0x017FFF, "EG"),
    (0x020000, 0x027FFF, "MA"),
    (0x06A000, 0x06A3FF, "QA"),
    (0x0A0000, 0x0A7FFF, "DZ"),
    (0x0AC000, 0x0ACFFF, "CO"),
    (0x0D0000, 0x0D7FFF, "MX"),
    (0x0D8000, 0x0DFFFF, "VE"),
    (0x100000, 0x1FFFFF, "RU"),
    (0x300000, 0x33FFFF, "IT"),
    (0x340000, 0x37FFFF, "ES"),
    (0x380000, 0x3BFFFF, "FR"),
    (0x3C0000, 0x3FFFFF, "DE"),
    (0x400000, 0x43FFFF, "GB"),
    (0x440000, 0x447FFF, "AT"),
    (0x448000, 0x44FFFF, "BE"),
    (0x450000, 0x457FFF, "BG"),
    (0x458000, 0x45FFFF, "DK"),
    (0x460000, 0x467FFF, "FI"),
    (0x468000, 0x46FFFF, "GR"),
    (0x470000, 0x477FFF, "HU"),
    (0x478000, 0x47FFFF, "NO"),
    (0x480000, 0x487FFF, "NL"),
    (0x488000, 0x48FFFF, "PL"),
    (0x490000, 0x497FFF, "PT"),
    (0x498000, 0x49FFFF, "CZ"),
    (0x4A0000, 0x4A7FFF, "RO"),
    (0x4A8000, 0x4AFFFF, "SE"),
    (0x4B0000, 0x4B7FFF, "CH"),
    (0x4B8000, 0x4BFFFF, "TR"),
    (0x4C0000, 0x4C7FFF, "RS"),
    (0x4CA000, 0x4CAFFF, "IE"),
    (0x4CC000, 0x4CCFFF, "IS"),
    (0x4D0000, 0x4D03FF, "LU"),
    (0x4D2000, 0x4D23FF, "MT"),
    (0x501C00, 0x501FFF, "HR"),
    (0x502C00, 0x502FFF, "LV"),
    (0x503C00, 0x503FFF, "LT"),
    (0x505C00, 0x505FFF, "SK"),
    (0x506C00, 0x506FFF, "SI"),
    (0x508000, 0x50FFFF, "UA"),
    (0x511000, 0x5113FF, "EE"),
    (0x706000, 0x706FFF, "KW"),
    (0x70C000, 0x70C3FF, "OM"),
    (0x710000, 0x717FFF, "SA"),
    (0x718000, 0x71FFFF, "KR"),
    (0x728000, 0x72FFFF, "IQ"),
    (0x730000, 0x737FFF, "IR"),
    (0x738000, 0x73FFFF, "IL"),
    (0x740000, 0x747FFF, "JO"),
    (0x750000, 0x757FFF, "MY"),
    (0x758000, 0x75FFFF, "PH"),
    (0x760000, 0x767FFF, "PK"),
    (0x768000, 0x76FFFF, "SG"),
    (0x780000, 0x7BFFFF, "CN"),
    (0x7C0000, 0x7FFFFF, "AU"),
    (0x800000, 0x83FFFF, "IN"),
    (0x840000, 0x87FFFF, "JP"),
    (0x880000, 0x887FFF, "TH"),
    (0x894000, 0x894FFF, "BH"),
    (0x896000, 0x896FFF, "AE"),
    (0x899000, 0x8993FF, "TW"),
    (0x8A0000, 0x8A7FFF, "ID"),
    (0xA00000, 0xAFFFFF, "US"),
    (0xC00000, 0xC3FFFF, "CA"),
    (0xC80000, 0xC87FFF, "NZ"),
    (0xE00000, 0xE3FFFF, "AR"),
    (0xE40000, 0xE7FFFF, "BR"),
    (0xE80000, 0xE80FFF, "CL"),
];

pub fn parse_hex(hex: &str) -> Option<u32> {
    let h = hex.trim().trim_start_matches('~');
    if hex.trim().starts_with('~') || h.len() != 6 {
        return None;
    }
    u32::from_str_radix(h, 16).ok()
}

pub fn country_of(hex: &str) -> Option<&'static str> {
    let a = parse_hex(hex)?;
    BLOCKS.iter().find(|(lo, hi, _)| (*lo..=*hi).contains(&a)).map(|b| b.2)
}

/// The block the US assigns to its military aircraft.
pub fn is_us_military_block(hex: &str) -> bool {
    parse_hex(hex).is_some_and(|a| (0xADF7C8..=0xAFFFFF).contains(&a))
}

/// Aircraft worth calling out wherever they are: rare, strategic or VIP. Returns a short name.
/// Looked up by type designator first, then by the callsigns some of them always use.
pub fn notable(icao_type: Option<&str>, callsign: Option<&str>, hex: &str) -> Option<&'static str> {
    let t = icao_type.map(|t| t.trim().to_ascii_uppercase()).unwrap_or_default();
    let by_type = match t.as_str() {
        "E4" => Some("E-4B NIGHTWATCH"),
        // A US military 747-200 is an E-4B or one of the two VC-25As.
        "B742" if is_us_military_block(hex) => Some("E-4B / VC-25A"),
        "VC25" => Some("VC-25 PRESIDENTIAL"),
        "E6" => Some("E-6B TACAMO"),
        "B2" => Some("B-2 SPIRIT"),
        "B52" => Some("B-52 BOMBER"),
        "B1" => Some("B-1B BOMBER"),
        "TU95" => Some("TU-95 BEAR"),
        "T160" => Some("TU-160 BLACKJACK"),
        "TU22" => Some("TU-22M BACKFIRE"),
        "U2" => Some("U-2 DRAGON LADY"),
        "R135" => Some("RC-135 RECON"),
        "E3TF" | "E3CF" => Some("E-3 AWACS"),
        "E737" => Some("E-7 WEDGETAIL"),
        "E8" => Some("E-8 JSTARS"),
        "A50" => Some("A-50 MAINSTAY"),
        "Q4" => Some("RQ-4 GLOBAL HAWK"),
        "F22" => Some("F-22 RAPTOR"),
        _ => None,
    };
    if by_type.is_some() {
        return by_type;
    }
    let cs = callsign.map(|c| c.trim().to_ascii_uppercase()).unwrap_or_default();
    let digits_after = |p: &str| cs.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.len() <= 5 && r.chars().all(|c| c.is_ascii_digit()));
    if cs == "AF1" || cs == "AIRFORCE1" {
        Some("AIR FORCE ONE")
    } else if cs == "AF2" {
        Some("AIR FORCE TWO")
    } else if digits_after("SAM") {
        Some("SPECIAL AIR MISSION")
    } else if digits_after("FORTE") {
        Some("RQ-4 GLOBAL HAWK")
    } else if digits_after("GORDO") {
        Some("E-4B NIGHTWATCH")
    } else {
        None
    }
}

/// Address blocks set aside for military aircraft, for telling them apart in what your own
/// receiver hears (the community feeds have their own lists). A commonly shared open-source
/// list; coverage of smaller air forces is incomplete.
const MIL_BLOCKS: &[(u32, u32)] = &[
    (0xADF7C8, 0xAFFFFF), // US
    (0x010070, 0x01008F), // EG
    (0x0A4000, 0x0A4FFF), // DZ
    (0x33FF00, 0x33FFFF), // IT
    (0x350000, 0x37FFFF), // ES
    (0x3AA000, 0x3AFFFF), // FR
    (0x3B7000, 0x3BFFFF), // FR
    (0x3EA000, 0x3EBFFF), // DE
    (0x3F4000, 0x3FBFFF), // DE
    (0x400000, 0x40003F), // GB
    (0x43C000, 0x43CFFF), // GB
    (0x444000, 0x446FFF), // AT
    (0x44F000, 0x44FFFF), // BE
    (0x457000, 0x457FFF), // BG
    (0x45F400, 0x45F4FF), // DK
    (0x468000, 0x4683FF), // GR
    (0x473C00, 0x473C0F), // HU
    (0x478100, 0x4781FF), // NO
    (0x480000, 0x480FFF), // NL
    (0x48D800, 0x48D87F), // PL
    (0x497C00, 0x497CFF), // PT
    (0x498420, 0x49842F), // CZ
    (0x4B7000, 0x4B7FFF), // CH
    (0x4B8200, 0x4B82FF), // TR
    (0x506F00, 0x506FFF), // SI
    (0x70C070, 0x70C07F), // OM
    (0x710258, 0x71028F), // SA
    (0x710380, 0x71039F), // SA
    (0x738A00, 0x738AFF), // IL
    (0x7C822E, 0x7C84FF), // AU
    (0x7C8800, 0x7C88FF), // AU
    (0x7C9000, 0x7CBFFF), // AU
    (0x7D0000, 0x7FFFFF), // AU
    (0x800200, 0x8002FF), // IN
    (0xC20000, 0xC3FFFF), // CA
    (0xE40000, 0xE41FFF), // BR
    (0xE80600, 0xE806FF), // CL
];

pub fn in_military_block(hex: &str) -> bool {
    parse_hex(hex).is_some_and(|a| MIL_BLOCKS.iter().any(|(lo, hi)| (*lo..=*hi).contains(&a)))
}

/// Callsign prefixes only air forces and their transport commands use, followed by a number.
const MIL_CALLSIGNS: &[&str] = &[
    "RCH", "REACH", "CNV", "PAT", "SAM", "SPAR", "VENUS", "DUKE", "TOPCAT", "NAVY", "ARMY", "EVAC", "KING", "JAKE", "PEDRO", "TEAL", "HOMER",
    "ETHYL", "PACK", "GOLD", "BOLT", "FORTE", "GORDO", "IRON", "SNTRY", "LAGR", "QUID", "TARTN", "RRR", "ASCOT", "KITTY", "CFC", "GAF", "GAM", "CTM",
    "COTAM", "BAF", "NATO", "MMF", "IAM", "AME", "PLF", "HUAF", "TUAF",
];

pub fn military_callsign(cs: &str) -> bool {
    let cs = cs.trim().to_ascii_uppercase();
    MIL_CALLSIGNS.iter().any(|p| cs.strip_prefix(p).is_some_and(|r| !r.is_empty() && r.len() <= 5 && r.chars().all(|c| c.is_ascii_alphanumeric()) && r.chars().next().is_some_and(|c| c.is_ascii_digit())))
}

/// What a squawk is generally used for, beyond the three emergency codes. These differ by
/// country; the meaning shown is the usual one.
pub fn squawk_meaning(sq: &str) -> Option<&'static str> {
    match sq {
        "7500" => Some("HIJACK"),
        "7600" => Some("RADIO FAILURE"),
        "7700" => Some("EMERGENCY"),
        "7400" => Some("UAV LOST LINK"),
        "7777" => Some("INTERCEPT / AIR DEFENCE (US)"),
        "0000" => Some("MILITARY / NO DISCRETE CODE"),
        "1277" => Some("SEARCH AND RESCUE (US)"),
        "1200" => Some("VFR (N. AMERICA)"),
        "7000" => Some("VFR (EUROPE)"),
        "2000" => Some("NO CODE ASSIGNED"),
        "4000" => Some("MILITARY OPS / WARNING AREA (US)"),
        "7001" => Some("LOW-LEVEL MILITARY (UK)"),
        "7004" => Some("AEROBATICS / DISPLAY"),
        "0030" => Some("FIR LOST (UK)"),
        _ => None,
    }
}

pub fn emergency_squawk(sq: &str) -> Option<&'static str> {
    match sq {
        "7500" => Some("HIJACK"),
        "7600" => Some("RADIO FAILURE"),
        "7700" => Some("EMERGENCY"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn military_blocks_and_callsigns() {
        assert!(in_military_block("ae1460"));
        assert!(in_military_block("43C6E1"));
        assert!(!in_military_block("a12345"), "US civil");
        assert!(!in_military_block("~ae1460"), "non-ICAO addresses don't count");
        assert!(military_callsign("RCH871"));
        assert!(military_callsign("ascot4"));
        assert!(military_callsign("NATO01"));
        assert!(!military_callsign("RCHXYZ"));
        assert!(!military_callsign("SAMSUNG"));
        assert!(!military_callsign("UAL123"));
        assert_eq!(squawk_meaning("7400"), Some("UAV LOST LINK"));
        assert_eq!(squawk_meaning("4521"), None);
    }

    #[test]
    fn type_designators_win_over_guesses() {
        let t = classify(Some("K35R"), Some("BOEING KC-135R Stratotanker"), Some("A5"));
        assert_eq!(t.role, Tanker);
        assert_eq!(t.name, Some("KC-135R Stratotanker"));
        assert_eq!(classify(Some("c17"), None, None).role, Transport, "case-insensitive");
        assert_eq!(classify(Some("H60"), None, Some("A3")).role, Helo);
    }

    #[test]
    fn unknown_types_fall_back_to_category_then_description() {
        assert_eq!(classify(Some("ZZZZ"), None, Some("A7")).role, Helo);
        assert_eq!(classify(None, None, Some("B6")).role, Uav);
        assert_eq!(classify(None, Some("Airbus Helicopters UH-72A Lakota"), None).role, Helo);
        assert_eq!(classify(None, Some("Lockheed Martin KC-130J Hercules"), None).role, Tanker);
        assert_eq!(classify(None, Some("General Atomics MQ-9 Reaper"), None).role, Uav);
        assert_eq!(classify(None, None, None).role, Unknown);
        assert_eq!(classify(None, Some("Some business jet"), None).role, Unknown);
    }

    /// Symbols must exist in common terminal fonts (JetBrains Mono has every one of these), or
    /// the terminal borrows a CJK glyph that may be drawn two cells wide.
    #[test]
    fn symbols_come_from_the_safe_set() {
        const SAFE: &str = "■□▪▫▲△▴▵▶▷▸▹►▻▼▽▾▿◀◁◂◃◄◅◆◇◈◉◊○◌◎●◔◕◦◧◨◩◪◫◯╋";
        for r in Role::ALL {
            assert!(SAFE.contains(r.symbol()), "{r:?} {}", r.symbol());
        }
    }

    #[test]
    fn every_role_has_a_distinct_symbol() {
        let mut seen = std::collections::HashSet::new();
        for r in Role::ALL {
            assert!(seen.insert(r.symbol()), "{r:?}");
        }
    }

    #[test]
    fn countries_from_addresses() {
        assert_eq!(country_of("ae1460"), Some("US"));
        assert_eq!(country_of("43c6f2"), Some("GB"));
        assert_eq!(country_of("3f4a2b"), Some("DE"));
        assert_eq!(country_of("478100"), Some("NO"));
        assert_eq!(country_of("c2b4d1"), Some("CA"));
        assert_eq!(country_of("~1a2b3c"), None, "non-ICAO TIS-B address");
        assert_eq!(country_of("zzzzzz"), None);
        assert!(is_us_military_block("ae1460"));
        assert!(!is_us_military_block("a1b2c3"));
    }

    #[test]
    fn notable_aircraft() {
        assert_eq!(notable(Some("E4"), None, "adfeb7"), Some("E-4B NIGHTWATCH"));
        assert_eq!(notable(Some("b2"), Some("SPIRT21"), "ae0000"), Some("B-2 SPIRIT"));
        assert_eq!(notable(Some("B742"), None, "adfeb7"), Some("E-4B / VC-25A"));
        assert_eq!(notable(Some("B742"), None, "730000"), None, "not a US military 747");
        assert_eq!(notable(Some("C32"), Some("SAM44"), "ae0000"), Some("SPECIAL AIR MISSION"));
        assert_eq!(notable(None, Some("SAMSON1"), "ae0000"), None);
        assert_eq!(notable(Some("GLF5"), Some("FORTE11"), "ae0000"), Some("RQ-4 GLOBAL HAWK"));
        assert_eq!(notable(Some("K35R"), Some("RCH871"), "ae0000"), None);
        assert_eq!(notable(None, None, "ae0000"), None);
    }

    #[test]
    fn emergency_codes() {
        assert_eq!(emergency_squawk("7700"), Some("EMERGENCY"));
        assert_eq!(emergency_squawk("1200"), None);
    }
}
