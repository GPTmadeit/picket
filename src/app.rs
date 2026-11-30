//! Everything the scope knows and does between frames: tracks, view, sweep, alerts, input.

use crate::config::{Config, Home};
use crate::feed::{Domain, FeedId, FeedStatus, Snapshot};
use crate::geo::{self, LatLon, Projection};
use crate::geocode::Place;
use crate::mapdata::MapData;
use crate::scope::ScopeCache;
use crate::theme::{self, OmarchyWatch, Palette};
use crate::tracks::{Change, Paint, Tracks};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::collections::VecDeque;
use std::sync::mpsc::Sender;

pub const RANGES: [f64; 24] = [
    2.0, 3.0, 5.0, 7.5, 10.0, 15.0, 20.0, 30.0, 40.0, 50.0, 75.0, 100.0, 150.0, 200.0, 250.0, 300.0, 400.0, 500.0, 750.0, 1000.0, 1500.0, 2000.0,
    3000.0, 5000.0,
];

pub enum Msg {
    Snapshot(Snapshot),
    Geocoded(Result<Place, String>),
    Update(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LabelMode {
    Full,
    Brief,
    Off,
}

impl LabelMode {
    fn parse(s: &str) -> LabelMode {
        match s {
            "brief" => LabelMode::Brief,
            "off" => LabelMode::Off,
            _ => LabelMode::Full,
        }
    }
    fn name(self) -> &'static str {
        match self {
            LabelMode::Full => "full",
            LabelMode::Brief => "brief",
            LabelMode::Off => "off",
        }
    }
    fn next(self) -> LabelMode {
        match self {
            LabelMode::Full => LabelMode::Brief,
            LabelMode::Brief => LabelMode::Off,
            LabelMode::Off => LabelMode::Full,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum EvKind {
    New,
    Lost,
    Close,
    Emergency,
    Notable,
    /// Something a track is doing: refuelling, flying in formation, orbiting.
    Activity,
    Info,
    Warn,
    /// A contact on the watchlist turned up.
    Watch,
    /// Something about a contact doesn't add up (`osint::Flag`).
    Flag,
}

impl EvKind {
    pub fn tag(self) -> &'static str {
        match self {
            EvKind::New => "NEW ",
            EvKind::Lost => "LOST",
            EvKind::Close => "NEAR",
            EvKind::Emergency => "EMRG",
            EvKind::Notable => "RARE",
            EvKind::Activity => "ACT ",
            EvKind::Info => "INFO",
            EvKind::Warn => "WARN",
            EvKind::Watch => "WTCH",
            EvKind::Flag => "FLAG",
        }
    }
}

pub struct LogLine {
    pub t: f64,
    pub kind: EvKind,
    pub text: String,
}

pub struct Banner {
    pub text: String,
    pub kind: EvKind,
    pub until: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum InputKind {
    Goto,
    Filter,
    AisKey,
}

/// The log line for a feed that stopped answering. A rate limit isn't an outage, so it says so.
fn feed_down_text(name: &str, err: Option<&str>) -> String {
    match err {
        Some(e) if e.starts_with("RATE LIMITED") => format!("FEED {name} {e}"),
        e => format!("FEED {name} DOWN: {}", e.unwrap_or_default()),
    }
}

/// Rough regions, for saying where the world's military traffic is when none is near you.
pub const REGIONS: [&str; 7] = ["N AMERICA", "S AMERICA", "EUROPE", "AFRICA/MIDEAST", "ASIA", "OCEANIA", "OPEN OCEAN"];

pub fn region_of(p: LatLon) -> usize {
    let (la, lo) = (p.lat, p.lon);
    let north_america = ((-170.0..=-50.0).contains(&lo) && la >= 7.0 && !(la < 12.5 && lo > -77.5)) || (la > 59.0 && (-75.0..=-10.0).contains(&lo));
    if north_america {
        0
    } else if (-95.0..=-30.0).contains(&lo) && la < 12.5 {
        1
    } else if (35.0..=72.0).contains(&la) && (-25.0..=45.0).contains(&lo) {
        2
    } else if ((-36.0..35.0).contains(&la) && (-20.0..=63.0).contains(&lo)) || ((35.0..=42.0).contains(&la) && (35.0..=63.0).contains(&lo)) {
        3
    } else if la >= -11.0 && (lo > 45.0 || lo < -170.0) {
        4
    } else if la < 0.0 && (lo >= 110.0 || lo <= -130.0) {
        5
    } else {
        6
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Overlay {
    None,
    Help,
    Layers,
    Input { kind: InputKind, text: String, error: Option<String> },
    Intro { start: f64 },
    /// The most notable contacts up now, and the day's most notable sightings.
    Notable { since: f64 },
    /// What the sightings log says about the last 30 days.
    Stats,
    /// Where to look the selected contact up.
    Lookup { hex: String },
}

/// Where a contact was when it dropped off the feeds; drawn as a fading mark for a while.
#[derive(Clone, Debug)]
pub struct Ghost {
    pub pos: LatLon,
    pub ident: String,
    pub sea: bool,
    pub t: f64,
}

pub const GHOST_S: f64 = 90.0;

/// One row of the "most notable up now" ranking.
#[derive(Clone, Debug)]
pub struct Top {
    pub hex: String,
    pub score: u32,
    pub range: f64,
    pub bearing: f64,
}

/// A track inside the scope this frame.
#[derive(Clone, Debug)]
pub struct Vis {
    pub hex: String,
    /// Estimated position now.
    pub pos: LatLon,
    /// From home.
    pub range: f64,
    pub bearing: f64,
}

pub struct App {
    pub cfg: Config,
    pub map: MapData,
    pub home: LatLon,
    pub home_label: String,
    pub home_set: bool,
    /// The user picked a new AO this run (so it's worth saving).
    pub home_changed: bool,
    /// The AIS key was set or removed in this run.
    pub key_changed: bool,
    pub center: LatLon,
    /// Where the zoom is going; `range_shown` eases toward it.
    pub range: f64,
    pub range_shown: f64,
    /// How far from the centre the scope can show (more than the range in open mode).
    pub reach: f64,
    pub tracks: Tracks,
    pub visible: Vec<Vis>,
    pub selected: Option<String>,
    pub follow: bool,
    pub statuses: Vec<FeedStatus>,
    pub snapshots: u64,
    /// When the aircraft feeds last answered.
    pub last_snapshot: Option<f64>,
    /// Military aircraft with a position, worldwide.
    pub global_count: usize,
    /// ...and where they are, by `REGIONS`.
    pub regions: [usize; 7],
    /// Military ships the AIS feeds are holding.
    pub global_sea: usize,
    /// The nearest tracks just outside the scope (nearest first), for the edge pointers.
    pub beyond: Vec<Vis>,
    /// Which domains have had their first good snapshot (Domain::bit).
    seen_domains: u8,
    /// Ships trickle in over the first minutes of AIS; until then, close ones aren't news.
    sea_quiet_until: f64,
    /// What the ship thread is told: the AIS key and the view.
    pub ships: Option<crate::ships::Shared>,
    pushed_view: Option<(LatLon, f64)>,
    no_key_logged: bool,
    pub log: VecDeque<LogLine>,
    pub banner: Option<Banner>,
    pub palette: Palette,
    pub theme_name: String,
    pub omarchy: Option<OmarchyWatch>,
    pub sweep_angle: f64,
    pub labels: LabelMode,
    pub overlay: Overlay,
    pub filter: Option<String>,
    pub panel: bool,
    pub update_available: Option<String>,
    pub demo: bool,
    pub quit: bool,
    pub frame: u64,
    pub scope: ScopeCache,
    pub dot_aspect: f64,
    pub scope_rect: Rect,
    pub list_hits: Vec<(u16, u16, u16, String)>,
    drag: Option<(u16, u16, LatLon)>,
    pub geocoding: bool,
    pub bell_pending: bool,
    pub focused: bool,
    pub now: f64,
    theme_check: f64,
    expire_check: f64,
    pub dirty_config: bool,
    tx: Option<Sender<Msg>>,
    /// Everything that came within `log_radius_nm` of home.
    pub recorder: crate::sightings::Recorder,
    /// The most notable contacts worldwide, best first.
    pub top: Vec<Top>,
    /// Alerts and new contacts, for `picket watch` to pass on. Only filled when `headless`.
    pub outbox: Vec<(EvKind, String)>,
    pub headless: bool,
    rank_check: f64,
    /// Contacts lost recently, for the scope's fading marks.
    pub ghosts: Vec<Ghost>,
    /// What tracks are doing (orbiting, formation, refuelling), by hex.
    pub doing: std::collections::HashMap<String, crate::behavior::Doing>,
    /// The sightings log, read for the overlays at most every few seconds.
    pub history: Vec<crate::sightings::Sighting>,
    history_at: f64,
    /// Activities already logged ("AAR:hex", "FLT:hex", "ORB:hex"), so each is said once.
    activity_said: std::collections::HashSet<String>,
    /// The last day flown again, when it's running.
    pub replay: Option<crate::replay::Replay>,
    /// Military airfields, for reading approaches and departures.
    fields: Vec<crate::behavior::Field>,
    /// Cursor on Target out to TAK, when `cot_out` is set.
    pub cot: Option<crate::cot::Out>,
    cot_at: f64,
    /// The watchlist was changed in this run (so it's worth saving).
    pub watch_changed: bool,
}

pub const CONUS: LatLon = LatLon::new(39.5, -98.35);

impl App {
    pub fn new(cfg: Config, map: MapData, demo: bool, now: f64, tx: Option<Sender<Msg>>) -> App {
        let (home, label, set) = match &cfg.home {
            Some(h) => (LatLon::new(h.lat, h.lon), h.label.clone(), true),
            None => (CONUS, "CONUS".to_string(), false),
        };
        let range = cfg.range_nm;
        let labels = LabelMode::parse(&cfg.labels);
        let mut app = App {
            map,
            home,
            home_label: label,
            home_set: set,
            home_changed: false,
            key_changed: false,
            center: home,
            range,
            range_shown: range,
            reach: range,
            tracks: Tracks::default(),
            visible: vec![],
            selected: None,
            follow: false,
            statuses: vec![],
            snapshots: 0,
            last_snapshot: None,
            global_count: 0,
            regions: [0; 7],
            global_sea: 0,
            beyond: vec![],
            seen_domains: 0,
            sea_quiet_until: 0.0,
            ships: None,
            pushed_view: None,
            no_key_logged: false,
            log: VecDeque::new(),
            banner: None,
            palette: theme::builtin("phosphor").expect("built-in theme"),
            theme_name: "phosphor".into(),
            omarchy: None,
            sweep_angle: 0.0,
            labels,
            overlay: Overlay::None,
            filter: None,
            panel: true,
            update_available: None,
            demo,
            quit: false,
            frame: 0,
            scope: ScopeCache::default(),
            dot_aspect: 1.0,
            scope_rect: Rect::default(),
            list_hits: vec![],
            drag: None,
            geocoding: false,
            bell_pending: false,
            focused: true,
            now,
            theme_check: now,
            expire_check: now,
            dirty_config: false,
            tx,
            recorder: crate::sightings::Recorder::new(cfg.log_radius_nm, !demo),
            top: vec![],
            outbox: vec![],
            headless: false,
            rank_check: 0.0,
            ghosts: vec![],
            doing: Default::default(),
            history: vec![],
            history_at: f64::NEG_INFINITY,
            activity_said: Default::default(),
            replay: None,
            fields: vec![],
            cot: None,
            cot_at: 0.0,
            watch_changed: false,
            cfg,
        };
        app.fields = app
            .map
            .places
            .iter()
            .filter(|p| p.kind == crate::mapdata::PlaceKind::Airbase)
            .map(|p| crate::behavior::Field { pos: LatLon::new(p.lat, p.lon), name: p.name.clone() })
            .collect();
        let t = app.cfg.theme.clone();
        app.apply_theme(&t);
        if !set {
            app.overlay = Overlay::Input { kind: InputKind::Goto, text: String::new(), error: None };
        } else if app.cfg.intro {
            app.overlay = Overlay::Intro { start: now };
        }
        if demo {
            app.push_log(now, EvKind::Info, "DEMO: SIMULATED TRAFFIC, NOT REAL AIRCRAFT".into());
        } else if let Some(url) = app.cfg.cot_out.clone() {
            match crate::cot::Out::open(&url) {
                Ok(o) => {
                    app.cot = Some(o);
                    app.push_log(now, EvKind::Info, format!("COT OUT TO {}", url.trim_start_matches("udp://").to_uppercase()));
                }
                Err(e) => app.push_log(now, EvKind::Warn, format!("COT OUT: {e:#}").to_uppercase()),
            }
        }
        app
    }

    // ---- themes -------------------------------------------------------------------------------

    pub fn theme_names(&self) -> Vec<String> {
        let mut v = vec![];
        if theme::omarchy_colors_path().is_some() {
            v.push("omarchy".to_string());
        }
        v.extend(theme::BUILTIN.iter().map(|s| s.to_string()));
        v
    }

    pub fn apply_theme(&mut self, name: &str) {
        if (name == "auto" || name == "omarchy")
            && let Some((p, w)) = OmarchyWatch::load()
        {
            self.palette = p;
            self.omarchy = Some(w);
            self.theme_name = "omarchy".into();
            return;
        }
        let n = if theme::builtin(name).is_some() { name } else { "phosphor" };
        self.palette = theme::builtin(n).expect("built-in theme");
        self.omarchy = None;
        self.theme_name = n.into();
    }

    pub fn theme_label(&self) -> String {
        self.palette.name.to_uppercase()
    }

    fn next_theme(&mut self) {
        let names = self.theme_names();
        let i = names.iter().position(|n| *n == self.theme_name).map(|i| (i + 1) % names.len()).unwrap_or(0);
        let n = names[i].clone();
        self.apply_theme(&n);
        self.cfg.theme = n;
        self.dirty_config = true;
        let shown = self.palette.name.to_uppercase();
        self.toast(format!("THEME {shown}"));
    }

    // ---- log and alerts -----------------------------------------------------------------------

    pub fn push_log(&mut self, t: f64, kind: EvKind, text: String) {
        self.log.push_back(LogLine { t, kind, text });
        while self.log.len() > 200 {
            self.log.pop_front();
        }
    }

    fn alert(&mut self, kind: EvKind, text: String) {
        let now = self.now;
        if self.headless {
            self.outbox.push((kind, text.clone()));
        }
        self.push_log(now, kind, text.clone());
        self.banner = Some(Banner { text, kind, until: now + if kind == EvKind::Emergency { 15.0 } else { 8.0 } });
        if self.cfg.bell {
            self.bell_pending = true;
        }
    }

    pub fn toast(&mut self, text: String) {
        self.banner = Some(Banner { text, kind: EvKind::Info, until: self.now + 2.5 });
    }

    // ---- messages -----------------------------------------------------------------------------

    pub fn on_msg(&mut self, m: Msg) {
        match m {
            Msg::Snapshot(s) => match &mut self.replay {
                Some(r) => r.hold(s),
                None => self.on_snapshot(s),
            },
            Msg::Geocoded(r) => {
                self.geocoding = false;
                match r {
                    Ok(p) => {
                        self.set_home(p.pos, p.label.clone());
                        self.overlay = Overlay::None;
                        let label = if self.cfg.mask_position { "(MASKED)".to_string() } else { p.label.to_uppercase() };
                        self.push_log(self.now, EvKind::Info, format!("AO SET {label}"));
                    }
                    Err(e) => {
                        if let Overlay::Input { error, .. } = &mut self.overlay {
                            *error = Some(e);
                        } else {
                            self.push_log(self.now, EvKind::Warn, e);
                        }
                    }
                }
            }
            Msg::Update(v) => {
                self.push_log(self.now, EvKind::Info, format!("PICKET {v} AVAILABLE: RUN picket update"));
                self.update_available = Some(v);
            }
        }
    }

    pub fn set_home(&mut self, pos: LatLon, label: String) {
        self.home = pos;
        self.center = pos;
        self.home_label = label.clone();
        self.home_set = true;
        self.home_changed = true;
        self.follow = false;
        self.cfg.home = Some(Home { lat: pos.lat, lon: pos.lon, label });
        self.dirty_config = true;
        self.quiet_close_alerts();
        self.recorder.close_all();
    }

    /// Marks traffic already inside the alert radius as announced. Returns how many there are.
    fn quiet_close_alerts(&mut self) -> usize {
        let (home, now, radius) = (self.home, self.now, self.cfg.alert_radius_nm);
        let mut n = 0;
        for t in self.tracks.map.values_mut() {
            let inside = t.estimate(now).is_some_and(|p| geo::range_bearing(home, p).0 <= radius);
            t.close_alerted = inside;
            n += inside as usize;
        }
        n
    }

    fn on_snapshot(&mut self, s: Snapshot) {
        let now = self.now;
        let covers = s.covers.iter().fold(0u8, |m, d| m | d.bit());
        for st in &s.statuses {
            let name = st.id.name().to_uppercase();
            if let Some(a) = &st.alarm {
                self.alert(EvKind::Warn, a.clone());
            }
            if st.id == FeedId::AisStream && st.error.as_deref() == Some(crate::ships::CONNECTING) {
                self.store_status(st);
                continue;
            }
            if st.id == FeedId::AisStream && st.error.as_deref() == Some(crate::ships::NO_KEY) {
                if !self.no_key_logged && !self.demo {
                    self.no_key_logged = true;
                    self.log.push_back(LogLine { t: now, kind: EvKind::Info, text: "SHIPS: PRESS a TO ADD AN AIS KEY".into() });
                }
                self.store_status(st);
                continue;
            }
            match self.statuses.iter_mut().find(|x| x.id == st.id) {
                Some(have) => {
                    let was_trying = have.error.as_deref() == Some(crate::ships::CONNECTING);
                    if (have.ok || was_trying) && !st.ok {
                        self.log.push_back(LogLine { t: now, kind: EvKind::Warn, text: feed_down_text(&name, st.error.as_deref()) });
                    } else if !have.ok && st.ok && !matches!(have.error.as_deref(), Some(crate::ships::NO_KEY | crate::ships::CONNECTING)) {
                        self.log.push_back(LogLine { t: now, kind: EvKind::Info, text: format!("FEED {name} BACK") });
                    } else if st.ok && !st.idle && (have.idle || matches!(have.error.as_deref(), Some(crate::ships::NO_KEY | crate::ships::CONNECTING))) && (st.id.is_sea() || st.id.is_local()) {
                        self.log.push_back(LogLine { t: now, kind: EvKind::Info, text: format!("FEED {name} UP") });
                    }
                }
                None => {
                    if !st.ok && st.error.as_deref() != Some(crate::ships::CONNECTING) {
                        self.log.push_back(LogLine { t: now, kind: EvKind::Warn, text: feed_down_text(&name, st.error.as_deref()) });
                    } else if st.ok && st.id.is_local() {
                        self.log.push_back(LogLine { t: now, kind: EvKind::Info, text: format!("FEED {name} UP") });
                    }
                }
            }
            self.store_status(st);
        }
        if s.statuses.iter().all(|st| !st.ok) && !s.statuses.is_empty() {
            self.snapshots += 1;
            return;
        }
        let first = covers & !self.seen_domains;
        if covers & Domain::Air.bit() != 0 {
            let mut regions = [0usize; 7];
            for c in s.contacts.iter().filter(|c| !c.is_sea()) {
                if let Some(p) = c.pos {
                    regions[region_of(p)] += 1;
                }
            }
            self.regions = regions;
            self.global_count = regions.iter().sum();
            self.last_snapshot = Some(s.at);
        }
        if covers & Domain::Sea.bit() != 0 {
            self.global_sea = s.contacts.iter().filter(|c| c.is_sea() && c.pos.is_some()).count();
            if first & Domain::Sea.bit() != 0 {
                self.sea_quiet_until = now + 300.0;
            }
        }
        self.snapshots += 1;
        let changes = self.tracks.apply(s, now);
        let (mut fresh_air, mut inside_air) = (0, 0);
        for ch in changes {
            if let Change::New(hex) = ch
                && let Some(t) = self.tracks.map.get_mut(&hex)
                && let Some(p) = t.estimate(now)
            {
                let dom = t.c.domain;
                let (r, b) = geo::range_bearing(self.home, p);
                let (from_center, _) = geo::range_bearing(self.center, p);
                // Traffic already about when the scope (or the AIS feed) comes up isn't news.
                let quiet = first & dom.bit() != 0 || (dom == Domain::Sea && now < self.sea_quiet_until);
                if quiet && r <= self.cfg.alert_radius_nm {
                    t.close_alerted = true;
                    inside_air += (dom == Domain::Air) as usize;
                }
                if from_center <= self.reach {
                    fresh_air += (dom == Domain::Air) as usize;
                    t.announced = true;
                    if !quiet {
                        let text = format!("{} {} {:03.0}°/{:.0}NM {}", t.c.ident(), t.type_label(), b, r, t.alt_words());
                        if self.headless {
                            self.outbox.push((EvKind::New, text.clone()));
                        }
                        self.log.push_back(LogLine { t: now, kind: EvKind::New, text });
                    }
                }
            }
        }
        if first & Domain::Air.bit() != 0 {
            self.push_log(now, EvKind::Info, format!("AIR: {fresh_air} IN SCOPE, {} WORLDWIDE", self.global_count));
            if fresh_air == 0 && self.global_count > 0 {
                let here = self.regions[region_of(self.home)];
                self.push_log(now, EvKind::Info, format!("{here} MIL AIRCRAFT UP IN {}", REGIONS[region_of(self.home)]));
            }
            if inside_air > 0 {
                self.push_log(now, EvKind::Info, format!("{inside_air} ALREADY INSIDE {} NM", crate::scope::fmt_nm(self.cfg.alert_radius_nm)));
            }
        }
        self.seen_domains |= first;
        while self.log.len() > 200 {
            self.log.pop_front();
        }
    }

    fn store_status(&mut self, st: &FeedStatus) {
        match self.statuses.iter_mut().find(|x| x.id == st.id) {
            Some(have) => *have = st.clone(),
            None => {
                self.statuses.push(st.clone());
                // Aircraft feeds first, then ships, whichever answered first.
                let rank = |id: FeedId| FeedId::ALL.iter().chain(FeedId::LOCAL.iter()).chain(FeedId::SEA.iter()).position(|f| *f == id).unwrap_or(9);
                self.statuses.sort_by_key(|s| rank(s.id));
            }
        }
    }

    /// Tells the ship thread the key and where to look.
    pub fn push_ship_settings(&mut self) {
        if let Some(sh) = &self.ships
            && let Ok(mut w) = sh.lock()
        {
            w.key = self.cfg.ais_key();
            w.world = self.cfg.ais_area == "world";
            w.view = Some((self.center, self.reach));
            self.pushed_view = w.view;
        }
    }

    // ---- per-frame update ---------------------------------------------------------------------

    pub fn update(&mut self, dt: f64, now: f64) {
        let now = self.replay_step(dt).unwrap_or(now);
        self.now = now;
        self.frame = self.frame.wrapping_add(1);
        // Zoom eases in log space so every step feels the same.
        let (a, b) = (self.range_shown.ln(), self.range.ln());
        let k = 1.0 - (-dt * 14.0).exp();
        let next = a + (b - a) * k;
        self.range_shown = if (next - b).abs() < 0.002 { self.range } else { next.exp() };

        if now - self.theme_check > 2.0 {
            self.theme_check = now;
            if self.omarchy.as_ref().is_some_and(|w| w.changed()) {
                self.apply_theme("omarchy");
                let n = self.palette.name.to_uppercase();
                self.toast(format!("THEME {n}"));
            }
        }
        if now - self.expire_check > 1.0 {
            self.expire_check = now;
            let going: std::collections::HashMap<String, (String, bool)> = self
                .tracks
                .map
                .iter()
                .filter(|(_, t)| now - t.last_listed > crate::tracks::DROP_AFTER_S)
                .map(|(h, t)| (h.clone(), (t.c.short_ident(), t.is_sea())))
                .collect();
            self.ghosts.retain(|g| now - g.t < GHOST_S);
            for ch in self.tracks.expire(now) {
                if let Change::Lost(hex) = ch {
                    if let Some(i) = self.visible.iter().position(|v| v.hex == hex) {
                        let v = self.visible.remove(i);
                        if let Some((ident, sea)) = going.get(&hex) {
                            self.ghosts.push(Ghost { pos: v.pos, ident: ident.clone(), sea: *sea, t: now });
                        }
                        self.push_log(now, EvKind::Lost, format!("{} LAST {:03.0}°/{:.0}NM", hex.to_uppercase(), v.bearing, v.range));
                    }
                    if self.selected.as_deref() == Some(hex.as_str()) {
                        self.selected = None;
                        self.follow = false;
                    }
                }
            }
        }
        if matches!(self.overlay, Overlay::Notable { .. } | Overlay::Stats) {
            self.refresh_history(now);
        }
        if now - self.rank_check > 2.0 {
            self.rank_check = now;
            self.rank_and_record(now);
        }
        if self.banner.as_ref().is_some_and(|b| now > b.until) {
            self.banner = None;
        }

        if self.follow {
            match self.selected.as_ref().and_then(|h| self.tracks.get(h)).and_then(|t| t.estimate(now)) {
                Some(p) => self.center = p,
                None => self.follow = false,
            }
        }

        self.refresh_visible(now);
        self.sweep(dt, now);
        if self.replay.is_none() {
            self.check_alerts();
        }
        self.send_cot(now);
        if self.ships.is_some() {
            let (c, r) = (self.center, self.reach);
            let moved = self.pushed_view.is_none_or(|(pc, pr)| geo::range_bearing(pc, c).0 > pr * 0.05 || (pr - r).abs() > pr * 0.05);
            if moved {
                self.push_ship_settings();
            }
        }
    }

    /// Ranks every track worldwide and notes the ones near home in the sightings log.
    fn rank_and_record(&mut self, now: f64) {
        let positions: Vec<(String, LatLon)> = self.tracks.map.iter().filter_map(|(h, t)| Some((h.clone(), t.estimate(now)?))).collect();
        let refs: Vec<(&str, LatLon)> = positions.iter().map(|(h, p)| (h.as_str(), *p)).collect();
        self.doing = crate::behavior::assess(&self.tracks.map, &refs, &self.fields, now);
        self.announce_activity();
        self.check_watchlist(now);
        let mut top = Vec::with_capacity(self.tracks.map.len());
        let radius = self.cfg.log_radius_nm.max(self.cfg.alert_radius_nm);
        for (hex, p) in &positions {
            let Some(t) = self.tracks.map.get(hex) else { continue };
            let (range, bearing) = geo::range_bearing(self.home, *p);
            if self.home_set && !t.is_stale(now) && self.replay.is_none() {
                self.recorder.observe(t, self.home, *p, now);
            }
            let extra = self.doing.get(hex).map(|d| d.score()).unwrap_or(0);
            top.push(Top { hex: hex.clone(), score: crate::rank::track_score(t, range, radius) + extra, range, bearing });
        }
        top.sort_by(|a, b| b.score.cmp(&a.score).then(a.range.total_cmp(&b.range)));
        top.truncate(30);
        self.top = top;
        if self.replay.is_none() {
            self.recorder.tick(now);
        }
    }

    /// Matches every track, worldwide, against the watchlist, and announces new hits.
    fn check_watchlist(&mut self, now: f64) {
        if self.replay.is_some() {
            return;
        }
        let mut fire = vec![];
        for t in self.tracks.map.values_mut() {
            t.watched = crate::osint::watch_hit(&self.cfg.watchlist, &t.c).cloned();
            match (&t.watched, t.watch_alerted) {
                // Said once it has a position, so the alert says where.
                (Some(w), false) if let Some(p) = t.estimate(now) => {
                    t.watch_alerted = true;
                    let (r, b) = geo::range_bearing(self.home, p);
                    let at = if r < 1.0 { format!("{:03.0}°/{}", b, fmt_short_range(r)) } else { format!("{:03.0}°/{:.0}NM", b, r) };
                    fire.push(format!("WATCHLIST {}: {} {} {at} FROM AO, {}", w.to_uppercase(), t.c.ident(), t.type_label(), REGIONS[region_of(p)]));
                }
                (None, true) => t.watch_alerted = false,
                _ => {}
            }
        }
        for f in fire {
            self.alert(EvKind::Watch, f);
        }
    }

    /// Adds the selected contact to the watchlist, or takes it off.
    fn toggle_watch(&mut self) {
        let Some(t) = self.selected.as_ref().and_then(|h| self.tracks.get(h)) else {
            self.toast("SELECT A TRACK FIRST (TAB)".into());
            return;
        };
        if let Some(w) = crate::osint::watch_hit(&self.cfg.watchlist, &t.c).cloned() {
            self.cfg.watchlist.retain(|x| *x != w);
            self.toast(format!("OFF THE WATCHLIST: {}", w.to_uppercase()));
        } else {
            let (k, ident, hex) = (crate::osint::watch_key(&t.c), t.c.ident(), t.c.hex.clone());
            self.toast(format!("WATCHING {ident} ({})", k.to_uppercase()));
            self.cfg.watchlist.push(k);
            // Don't announce what you've just picked.
            if let Some(t) = self.tracks.map.get_mut(&hex) {
                t.watch_alerted = true;
            }
        }
        self.watch_changed = true;
        self.dirty_config = true;
    }

    /// Writes what's on the scope now to KML, GeoJSON and CSV.
    fn export_now(&mut self) {
        let now = self.now;
        let items: Vec<crate::export::Item> = self.visible.iter().filter_map(|v| self.tracks.get(&v.hex).map(|t| crate::export::from_track(t, v.pos, now))).collect();
        if items.is_empty() {
            self.toast("NOTHING ON THE SCOPE TO EXPORT".into());
            return;
        }
        let Some(dir) = crate::export::default_dir() else {
            self.toast("NO STATE DIRECTORY TO EXPORT INTO".into());
            return;
        };
        match crate::export::write(&items, &dir, "all", "picket", now) {
            Ok(files) => {
                let shown = files.first().map(|f| f.with_extension("{kml,geojson,csv}").display().to_string()).unwrap_or_default();
                self.push_log(now, EvKind::Info, format!("EXPORTED {} CONTACTS TO {shown}", items.len()));
                self.toast(format!("EXPORTED {} CONTACTS (SEE LOG)", items.len()));
            }
            Err(e) => self.toast(format!("EXPORT FAILED: {e:#}").to_uppercase()),
        }
    }

    /// Sends what's on the scope (and every drone heard) to TAK every few seconds.
    fn send_cot(&mut self, now: f64) {
        if self.cot.is_none() || self.replay.is_some() || now - self.cot_at < 5.0 {
            return;
        }
        self.cot_at = now;
        let mut out = vec![];
        for v in &self.visible {
            let Some(t) = self.tracks.get(&v.hex) else { continue };
            if t.is_stale(now) {
                continue;
            }
            out.push(crate::cot::event(t, v.pos, now, 30.0));
            if let Some(op) = crate::cot::operator_event(t, now, 30.0) {
                out.push(op);
            }
        }
        if let Some(c) = &mut self.cot {
            for e in out {
                c.send(&e);
            }
        }
    }

    /// Starts the replay of the last day, if anything was recorded.
    pub fn start_replay(&mut self) {
        let now = self.now;
        let since = now - crate::replay::WINDOW_S;
        let trails = self.recorder.trails_since(since);
        let Some(first) = trails.iter().map(|t| t.start()).min_by(f64::total_cmp) else {
            self.toast("NOTHING RECORDED YET: THE REPLAY FILLS AS TRAFFIC PASSES".into());
            return;
        };
        let start = first.max(since);
        let spans = self.recorder.history(since).iter().map(|s| (s.first, s.last)).collect();
        let r = crate::replay::Replay {
            trails,
            start,
            end: now,
            t: start,
            speed: 600.0,
            playing: true,
            reset: false,
            live: std::mem::take(&mut self.tracks),
            live_log: std::mem::take(&mut self.log),
            live_ghosts: std::mem::take(&mut self.ghosts),
            pending: vec![],
            spans,
        };
        self.replay = Some(r);
        self.banner = None;
        self.follow = false;
        self.selected = None;
        self.reset_clocks();
        self.push_log(start, EvKind::Info, "REPLAY: THE LAST DAY NEAR YOU".into());
    }

    /// Back to the live picture, caught up with what the feeds said meanwhile.
    pub fn stop_replay(&mut self) {
        let Some(r) = self.replay.take() else { return };
        self.tracks = r.live;
        self.log = r.live_log;
        self.ghosts = r.live_ghosts;
        self.selected = None;
        self.follow = false;
        self.banner = None;
        self.now = crate::now();
        self.reset_clocks();
        for s in r.pending {
            self.on_snapshot(s);
        }
        self.toast("LIVE".into());
    }

    fn reset_clocks(&mut self) {
        self.rank_check = f64::NEG_INFINITY;
        self.expire_check = f64::NEG_INFINITY;
        self.theme_check = f64::NEG_INFINITY;
        self.activity_said.clear();
        self.doing.clear();
    }

    /// Moves the replay clock on and puts the recorded traffic where it was. Returns the replay
    /// time, or None when not replaying.
    fn replay_step(&mut self, dt: f64) -> Option<f64> {
        let r = self.replay.as_mut()?;
        if r.playing {
            r.t += dt * r.speed;
            if r.t >= r.end {
                r.t = r.end;
                r.playing = false;
            }
        }
        let t = r.t;
        let reset = std::mem::take(&mut r.reset);
        let snap = crate::replay::snapshot_at(&r.trails, t);
        if reset {
            self.tracks = Tracks::default();
            self.ghosts.clear();
            self.reset_clocks();
        }
        self.tracks.apply(snap, t);
        Some(t)
    }

    /// Logs refuelling, formations and orbits once each, when they're in view.
    fn announce_activity(&mut self) {
        let in_view: std::collections::HashMap<&str, &Vis> = self.visible.iter().map(|v| (v.hex.as_str(), v)).collect();
        let ident = |h: &str| self.tracks.get(h).map(|t| t.c.short_ident()).unwrap_or_else(|| h.to_uppercase());
        let mut live = std::collections::HashSet::new();
        let mut lines = vec![];
        for (hex, d) in &self.doing {
            let tanker = self.tracks.get(hex).is_some_and(|t| t.info.role == crate::milinfo::Role::Tanker);
            let mut said = |key: String, text: String| {
                if let Some(v) = in_view.get(hex.as_str())
                    && !self.activity_said.contains(&key)
                {
                    lines.push((key.clone(), format!("{text} {:03.0}°/{:.0}NM", v.bearing, v.range)));
                }
                live.insert(key);
            };
            if !d.aar.is_empty() && tanker {
                let who: Vec<String> = d.aar.iter().map(|h| ident(h)).collect();
                said(format!("AAR:{hex}"), format!("{} REFUELLING {}", ident(hex), who.join(" ")));
            }
            // A formation is said once, by its first member in name order.
            if !d.flight.is_empty() && d.flight.iter().all(|o| o.as_str() > hex.as_str()) {
                let who: Vec<String> = d.flight.iter().map(|h| ident(h)).collect();
                said(format!("FLT:{hex}"), format!("FLIGHT OF {} {} {}", d.flight.len() + 1, ident(hex), who.join(" ")));
            }
            if let Some(cw) = d.orbit {
                said(format!("ORB:{hex}"), format!("{} ORBITING {}", ident(hex), if cw { "CW" } else { "CCW" }));
            }
            if let Some((inbound, name)) = &d.field {
                let what = if *inbound { "APPROACH" } else { "DEPARTED" };
                said(format!("{what}:{hex}"), format!("{} {what} {}", ident(hex), name.to_uppercase()));
            }
        }
        // Once an activity ends it can be news again later.
        self.activity_said.retain(|k| live.contains(k));
        lines.sort();
        for (key, text) in lines {
            self.activity_said.insert(key);
            if self.headless {
                self.outbox.push((EvKind::Activity, text.clone()));
            }
            self.push_log(self.now, EvKind::Activity, text);
        }
    }

    /// Keeps `history` (the last 30 days of sightings) fresh while an overlay needs it.
    pub fn refresh_history(&mut self, now: f64) {
        if now - self.history_at < 5.0 {
            return;
        }
        self.history_at = now;
        self.history = self.recorder.history(now - 30.0 * 86400.0);
    }

    /// Writes out the sightings still in progress (on quit).
    pub fn finish(&mut self) {
        self.recorder.close_all();
    }

    fn passes_filter(&self, t: &crate::tracks::Track) -> bool {
        let layers = &self.cfg.layers;
        let shown = if t.is_sea() {
            layers.ships
        } else if t.is_drone() {
            layers.drones
        } else {
            layers.aircraft
        };
        if !shown {
            return false;
        }
        let Some(f) = &self.filter else { return true };
        let f = f.to_ascii_uppercase();
        let dest = t.c.ship.as_ref().and_then(|s| s.dest.as_deref());
        let fields = [
            t.c.callsign.as_deref(),
            t.c.reg.as_deref(),
            t.c.icao_type.as_deref(),
            t.c.desc.as_deref(),
            t.c.operator.as_deref(),
            Some(t.c.hex.as_str()),
            Some(t.info.role.code()),
            t.country,
            Some(t.c.domain.code()),
            dest,
        ];
        fields.iter().flatten().any(|s| s.to_ascii_uppercase().contains(&f)) || crate::osint::names(&t.c).iter().any(|n| n.to_ascii_uppercase().contains(&f))
    }

    fn refresh_visible(&mut self, now: f64) {
        let mut vis = Vec::with_capacity(self.tracks.map.len());
        let mut out: Vec<(f64, Vis)> = vec![];
        for (hex, t) in &self.tracks.map {
            let Some(p) = t.estimate(now) else { continue };
            if !self.passes_filter(t) {
                continue;
            }
            let (from_center, _) = geo::range_bearing(self.center, p);
            let (range, bearing) = geo::range_bearing(self.home, p);
            let v = Vis { hex: hex.clone(), pos: p, range, bearing };
            if from_center > self.reach * 1.001 {
                out.push((from_center, v));
            } else {
                vis.push(v);
            }
        }
        vis.sort_by(|a, b| a.range.total_cmp(&b.range).then_with(|| a.hex.cmp(&b.hex)));
        self.visible = vis;
        out.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.hex.cmp(&b.1.hex)));
        self.beyond = out.into_iter().take(3).map(|(_, v)| v).collect();
    }

    fn sweep(&mut self, dt: f64, now: f64) {
        if !self.cfg.sweep {
            return;
        }
        let prev = self.sweep_angle;
        let adv = 360.0 * dt / self.cfg.sweep_seconds;
        self.sweep_angle = geo::norm_deg(prev + adv);
        let mut paint = vec![];
        for v in &self.visible {
            let (_, brg) = geo::range_bearing(self.center, v.pos);
            let unpainted = self.tracks.get(&v.hex).is_some_and(|t| t.painted.is_none());
            if adv >= 360.0 || geo::norm_deg(brg - prev) <= adv || (unpainted && dt == 0.0) {
                paint.push((v.hex.clone(), v.pos));
            }
        }
        for (hex, pos) in paint {
            if let Some(t) = self.tracks.map.get_mut(&hex) {
                t.painted = Some(Paint { pos, t: now });
            }
        }
    }

    fn check_alerts(&mut self) {
        let radius = self.cfg.alert_radius_nm;
        let mut fire = vec![];
        for v in &self.visible {
            let Some(t) = self.tracks.map.get_mut(&v.hex) else { continue };
            if let Some(e) = t.emergency() {
                if !t.emergency_alerted {
                    t.emergency_alerted = true;
                    fire.push((EvKind::Emergency, format!("{} {} {e} {:03.0}°/{:.0}NM", t.c.ident(), t.type_label(), v.bearing, v.range)));
                }
            } else {
                t.emergency_alerted = false;
            }
            if let Some(n) = t.notable
                && !t.notable_alerted
                && self.cfg.notable_alerts
                && !t.is_stale(self.now)
            {
                t.notable_alerted = true;
                fire.push((EvKind::Notable, format!("{n} {} {:03.0}°/{:.0}NM {}", t.c.ident(), v.bearing, v.range, t.alt_words())));
            }
            let new_flags = t.flags & !t.flags_said;
            if new_flags != 0 && !t.is_stale(self.now) {
                t.flags_said |= new_flags;
                for f in crate::osint::Flag::of(new_flags) {
                    let extra = if f == crate::osint::Flag::Jump { format!(" {:.0}NM", t.jump_nm) } else if f == crate::osint::Flag::Renamed { format!(" (WAS {})", t.renamed_from.clone().unwrap_or_default()) } else { String::new() };
                    fire.push((EvKind::Flag, format!("{} {}{extra} {:03.0}°/{}", t.c.ident(), f.words(), v.bearing, fmt_short_range(v.range))));
                }
            }
            if radius > 0.0 && self.home_set {
                if v.range <= radius && !t.close_alerted && !t.is_stale(self.now) {
                    t.close_alerted = true;
                    let heading = match t.c.track {
                        Some(trk) if (geo::angle_diff(trk, geo::norm_deg(v.bearing + 180.0))).abs() < 60.0 => "INBOUND",
                        Some(_) => "NEAR",
                        None => "NEAR",
                    };
                    let text = match &t.c.drone {
                        Some(d) => {
                            let op = d.op_pos.map(|p| {
                                let (r, b) = geo::range_bearing(self.home, p);
                                format!(" · {} {:03.0}°/{}", if d.op_kind == 0 { "TAKE-OFF" } else { "OPERATOR" }, b, fmt_short_range(r))
                            });
                            let h = d.height_m.map(|h| format!(" {h:.0}M {}", if d.height_agl { "AGL" } else { "ABOVE TAKE-OFF" })).unwrap_or_default();
                            format!("DRONE {} {:03.0}°/{}{h}{}", t.c.ident(), v.bearing, fmt_short_range(v.range), op.unwrap_or_default())
                        }
                        None => format!("{} {} {heading} {:03.0}°/{:.1}NM {}", t.c.ident(), t.type_label(), v.bearing, v.range, t.alt_words()),
                    };
                    fire.push((EvKind::Close, text));
                } else if v.range > radius * 1.25 {
                    t.close_alerted = false;
                }
            }
        }
        for (k, text) in fire {
            self.alert(k, text);
        }
    }

    // ---- view ---------------------------------------------------------------------------------

    pub fn zoom(&mut self, inward: bool) {
        let cur = self.range;
        let next = if inward { RANGES.iter().rev().find(|&&r| r < cur * 0.999).copied() } else { RANGES.iter().find(|&&r| r > cur * 1.001).copied() };
        if let Some(r) = next {
            self.range = r;
            self.cfg.range_nm = r;
            self.dirty_config = true;
        }
    }

    fn pan(&mut self, bearing: f64, frac: f64) {
        self.follow = false;
        self.center = geo::destination(self.center, bearing, self.range * frac);
    }

    pub fn selected_index(&self) -> Option<usize> {
        let s = self.selected.as_ref()?;
        self.visible.iter().position(|v| &v.hex == s)
    }

    fn cycle(&mut self, forward: bool) {
        if self.visible.is_empty() {
            self.selected = None;
            return;
        }
        let n = self.visible.len();
        let i = match self.selected_index() {
            Some(i) if forward => (i + 1) % n,
            Some(i) => (i + n - 1) % n,
            None if forward => 0,
            None => n - 1,
        };
        self.selected = Some(self.visible[i].hex.clone());
    }

    // ---- input --------------------------------------------------------------------------------

    pub fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Key(k) if k.kind != KeyEventKind::Release => self.on_key(k),
            Event::Mouse(m) => self.on_mouse(m),
            Event::Paste(s) => {
                if let Overlay::Input { text, .. } = &mut self.overlay {
                    text.push_str(s.lines().next().unwrap_or_default());
                }
            }
            Event::FocusGained => self.focused = true,
            Event::FocusLost => self.focused = false,
            _ => {}
        }
    }

    pub fn on_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && matches!(k.code, KeyCode::Char('c') | KeyCode::Char('q')) {
            self.quit = true;
            return;
        }
        match self.overlay.clone() {
            Overlay::Intro { .. } | Overlay::Help | Overlay::Notable { .. } | Overlay::Stats => {
                self.overlay = Overlay::None;
                return;
            }
            Overlay::Lookup { hex } => {
                let links = self.tracks.get(&hex).map(|t| crate::osint::links(&t.c, t.estimate(self.now))).unwrap_or_default();
                match k.code {
                    KeyCode::Char(c @ '1'..='9') => {
                        if let Some((what, url)) = links.get(c as usize - '1' as usize) {
                            match crate::osint::open(url) {
                                Ok(()) => self.toast(format!("OPENING {}", what.to_uppercase())),
                                Err(_) => {
                                    let how = crate::osint::copy(url);
                                    self.toast(format!("NO BROWSER: LINK COPIED TO {how}"));
                                }
                            }
                        }
                    }
                    KeyCode::Char('y') => {
                        let all: Vec<String> = links.iter().map(|(w, u)| format!("{w}: {u}")).collect();
                        let how = crate::osint::copy(&all.join("\n"));
                        self.toast(format!("{} LINKS COPIED TO {how}", all.len()));
                    }
                    _ => self.overlay = Overlay::None,
                }
                return;
            }
            Overlay::Input { kind, text, .. } => {
                match k.code {
                    KeyCode::Esc => {
                        if kind == InputKind::Goto && !self.home_set {
                            // No AO yet: show the whole of the lower 48 instead.
                            self.range = 1500.0;
                            self.range_shown = 1500.0;
                        }
                        self.overlay = Overlay::None;
                    }
                    KeyCode::Enter => self.submit(kind, text.trim().to_string()),
                    KeyCode::Backspace => {
                        if let Overlay::Input { text, .. } = &mut self.overlay {
                            text.pop();
                        }
                    }
                    KeyCode::Char(c) if !ctrl => {
                        if let Overlay::Input { text, .. } = &mut self.overlay
                            && text.chars().count() < 120
                        {
                            text.push(c);
                        }
                    }
                    _ => {}
                }
                return;
            }
            Overlay::Layers => {
                let l = &mut self.cfg.layers;
                match k.code {
                    KeyCode::Char('1') => l.coast = !l.coast,
                    KeyCode::Char('2') => l.borders = !l.borders,
                    KeyCode::Char('3') => l.states = !l.states,
                    KeyCode::Char('4') => l.cities = !l.cities,
                    KeyCode::Char('5') => l.bases = !l.bases,
                    KeyCode::Char('6') => l.rings = !l.rings,
                    KeyCode::Char('7') => l.trails = !l.trails,
                    KeyCode::Char('8') => l.vectors = !l.vectors,
                    KeyCode::Char('9') => l.aircraft = !l.aircraft,
                    KeyCode::Char('0') => l.ships = !l.ships,
                    KeyCode::Char('u') => l.installations = !l.installations,
                    KeyCode::Char('d') => l.drones = !l.drones,
                    KeyCode::Char('l') => self.cfg.land_fill = !self.cfg.land_fill,
                    KeyCode::Char('c') => self.cfg.crt = !self.cfg.crt,
                    KeyCode::Char('h') => self.cfg.alt_colors = !self.cfg.alt_colors,
                    KeyCode::Char('e') => self.cfg.effects = !self.cfg.effects,
                    KeyCode::Char('n') => self.cfg.daynight = !self.cfg.daynight,
                    _ => {
                        self.overlay = Overlay::None;
                        return;
                    }
                }
                self.dirty_config = true;
                return;
            }
            Overlay::None => {}
        }
        let fast = k.modifiers.contains(KeyModifiers::SHIFT);
        if let Some(r) = &mut self.replay {
            match k.code {
                KeyCode::Char(' ') => {
                    if !r.playing && r.t >= r.end {
                        r.seek(r.start - r.end);
                    }
                    r.playing = !r.playing;
                    return;
                }
                KeyCode::Left | KeyCode::Right => {
                    let mins = if fast { 60.0 } else { 10.0 };
                    r.seek(if k.code == KeyCode::Left { -mins * 60.0 } else { mins * 60.0 });
                    return;
                }
                KeyCode::Char('<') | KeyCode::Char(',') => {
                    r.faster(false);
                    return;
                }
                KeyCode::Char('>') | KeyCode::Char('.') => {
                    r.faster(true);
                    return;
                }
                KeyCode::Char('r') | KeyCode::Esc => {
                    self.stop_replay();
                    return;
                }
                _ => {}
            }
        }
        let step = if fast { 0.4 } else { 0.15 };
        match k.code {
            KeyCode::Char('r') => self.start_replay(),
            KeyCode::Char('q') => self.quit = true,
            KeyCode::Esc => {
                if self.filter.is_some() {
                    self.filter = None;
                } else {
                    self.selected = None;
                    self.follow = false;
                }
            }
            KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Char(']') => self.zoom(true),
            KeyCode::Char('-') | KeyCode::Char('_') | KeyCode::Char('[') => self.zoom(false),
            KeyCode::Up => self.pan(0.0, step),
            KeyCode::Down => self.pan(180.0, step),
            KeyCode::Left => self.pan(270.0, step),
            KeyCode::Right => self.pan(90.0, step),
            KeyCode::Char('c') | KeyCode::Home => {
                self.center = self.home;
                self.follow = false;
            }
            KeyCode::Tab | KeyCode::Char('n') => self.cycle(true),
            KeyCode::BackTab | KeyCode::Char('N') => self.cycle(false),
            KeyCode::Enter => {
                if let Some(p) = self.selected.as_ref().and_then(|h| self.tracks.get(h)).and_then(|t| t.estimate(self.now)) {
                    self.center = p;
                }
            }
            KeyCode::Char('f') => {
                if self.selected.is_some() {
                    self.follow = !self.follow;
                    self.toast(if self.follow { "FOLLOWING TRACK".into() } else { "FOLLOW OFF".into() });
                } else {
                    self.toast("SELECT A TRACK FIRST (TAB)".into());
                }
            }
            KeyCode::Char('l') => {
                self.labels = self.labels.next();
                self.cfg.labels = self.labels.name().into();
                self.dirty_config = true;
                self.toast(format!("LABELS {}", self.labels.name().to_uppercase()));
            }
            KeyCode::Char('m') => self.overlay = Overlay::Layers,
            KeyCode::Char('t') => self.next_theme(),
            KeyCode::Char('s') => {
                self.cfg.sweep = !self.cfg.sweep;
                self.dirty_config = true;
                self.toast(if self.cfg.sweep { "SWEEP ON".into() } else { "SWEEP OFF: CONTINUOUS DISPLAY".into() });
            }
            KeyCode::Char('<') | KeyCode::Char(',') => {
                self.cfg.sweep_seconds = (self.cfg.sweep_seconds * 1.25).min(30.0);
                self.dirty_config = true;
                self.toast(format!("SWEEP {:.1} S", self.cfg.sweep_seconds));
            }
            KeyCode::Char('>') | KeyCode::Char('.') => {
                self.cfg.sweep_seconds = (self.cfg.sweep_seconds / 1.25).max(1.0);
                self.dirty_config = true;
                self.toast(format!("SWEEP {:.1} S", self.cfg.sweep_seconds));
            }
            KeyCode::Char('g') => self.overlay = Overlay::Input { kind: InputKind::Goto, text: String::new(), error: None },
            KeyCode::Char('a') => self.overlay = Overlay::Input { kind: InputKind::AisKey, text: String::new(), error: None },
            KeyCode::Char('/') => self.overlay = Overlay::Input { kind: InputKind::Filter, text: self.filter.clone().unwrap_or_default(), error: None },
            KeyCode::Char('o') => {
                self.cfg.open_scope = !self.cfg.open_scope;
                self.dirty_config = true;
                self.toast(if self.cfg.open_scope { "OPEN SCOPE: MAP TO THE EDGES".into() } else { "ROUND SCOPE".into() });
            }
            KeyCode::Char('b') => {
                self.cfg.bell = !self.cfg.bell;
                self.dirty_config = true;
                self.toast(if self.cfg.bell { "ALERT BELL ON".into() } else { "ALERT BELL OFF".into() });
            }
            KeyCode::Char('p') => self.panel = !self.panel,
            KeyCode::Char('P') => {
                self.cfg.mask_position = !self.cfg.mask_position;
                self.dirty_config = true;
                self.toast(if self.cfg.mask_position { "POSITION MASKED".into() } else { "POSITION SHOWN".into() });
            }
            KeyCode::Char('?') | KeyCode::F(1) => self.overlay = Overlay::Help,
            KeyCode::Char('e') => {
                self.history_at = f64::NEG_INFINITY;
                self.overlay = Overlay::Notable { since: self.now - 86400.0 };
            }
            KeyCode::Char('i') => {
                self.history_at = f64::NEG_INFINITY;
                self.overlay = Overlay::Stats;
            }
            KeyCode::Char('w') => self.toggle_watch(),
            KeyCode::Char('x') => self.export_now(),
            KeyCode::Char('O') | KeyCode::Char('L') => match &self.selected {
                Some(h) if self.tracks.get(h).is_some() => self.overlay = Overlay::Lookup { hex: h.clone() },
                _ => self.toast("SELECT A TRACK FIRST (TAB)".into()),
            },
            KeyCode::Char('y') => {
                let first = self.selected.as_ref().and_then(|h| self.tracks.get(h)).and_then(|t| crate::osint::links(&t.c, t.estimate(self.now)).into_iter().next());
                match first {
                    Some((what, url)) => {
                        let how = crate::osint::copy(&url);
                        self.toast(format!("{} LINK COPIED TO {how}", what.to_uppercase()));
                    }
                    None => self.toast("SELECT A TRACK FIRST (TAB)".into()),
                }
            }
            _ => {}
        }
    }

    fn submit(&mut self, kind: InputKind, q: String) {
        match kind {
            InputKind::AisKey => {
                let k = q.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_string();
                let looks_wrong = !k.is_empty() && (!(16..=128).contains(&k.len()) || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
                if looks_wrong {
                    self.set_input_error("THAT DOESN'T LOOK LIKE AN AISSTREAM KEY: LETTERS AND DIGITS, ABOUT 40 OF THEM".into());
                    return;
                }
                self.cfg.aisstream_key = (!k.is_empty()).then_some(k);
                self.key_changed = true;
                self.dirty_config = true;
                self.overlay = Overlay::None;
                // Saved straight away (just the key), so it isn't lost if picket doesn't get to quit cleanly.
                if self.tx.is_some()
                    && let Ok(mut disk) = Config::load()
                {
                    disk.aisstream_key = self.cfg.aisstream_key.clone();
                    if let Err(e) = disk.save() {
                        self.push_log(self.now, EvKind::Warn, format!("COULDN'T SAVE THE KEY: {e}").to_uppercase());
                    }
                }
                self.push_ship_settings();
                let msg = if self.cfg.aisstream_key.is_some() { "AIS KEY SAVED: CONNECTING TO AISSTREAM.IO" } else { "AIS KEY REMOVED" };
                self.push_log(self.now, EvKind::Info, msg.into());
                self.toast(msg.into());
            }
            InputKind::Filter => {
                self.filter = (!q.is_empty()).then_some(q);
                self.overlay = Overlay::None;
            }
            InputKind::Goto => {
                if q.is_empty() {
                    self.set_input_error("TYPE AN ADDRESS, A PLACE, OR LAT, LON".into());
                    return;
                }
                if self.geocoding {
                    return;
                }
                if let Some(pos) = crate::geocode::parse_coords(&q) {
                    // Coordinates need no lookup.
                    self.on_msg(Msg::Geocoded(Ok(Place { pos, label: format!("{:.2}, {:.2}", pos.lat, pos.lon) })));
                    return;
                }
                let Some(tx) = self.tx.clone() else {
                    self.set_input_error("NO NETWORK IN THIS MODE: USE LAT, LON".into());
                    return;
                };
                self.set_input_error(String::new());
                self.geocoding = true;
                std::thread::spawn(move || {
                    let r = crate::geocode::resolve(&q).map_err(|e| format!("{e:#}").to_uppercase());
                    let _ = tx.send(Msg::Geocoded(r));
                });
            }
        }
    }

    fn set_input_error(&mut self, e: String) {
        if let Overlay::Input { error, .. } = &mut self.overlay {
            *error = (!e.is_empty()).then_some(e);
        }
    }

    fn on_mouse(&mut self, m: MouseEvent) {
        if !matches!(self.overlay, Overlay::None) {
            if matches!(m.kind, MouseEventKind::Down(_)) && !matches!(self.overlay, Overlay::Input { .. }) {
                self.overlay = Overlay::None;
            }
            return;
        }
        let (x, y) = (m.column, m.row);
        let in_scope = x >= self.scope_rect.x && x < self.scope_rect.right() && y >= self.scope_rect.y && y < self.scope_rect.bottom();
        match m.kind {
            MouseEventKind::ScrollUp => self.zoom(true),
            MouseEventKind::ScrollDown => self.zoom(false),
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some((_, _, _, hex)) = self.list_hits.iter().find(|(lx, ly, w, _)| y == *ly && x >= *lx && x < lx + w) {
                    self.selected = Some(hex.clone());
                    return;
                }
                if !in_scope {
                    return;
                }
                let best = self.scope.hits.iter().map(|(hx, hy, h)| ((*hx as i32 - x as i32).pow(2) + 4 * (*hy as i32 - y as i32).pow(2), h)).min_by_key(|(d, _)| *d);
                match best {
                    Some((d, h)) if d <= 8 => {
                        self.selected = Some(h.clone());
                    }
                    _ => self.drag = Some((x, y, self.center)),
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let (Some((sx, sy, start)), Some(g)) = (self.drag, self.scope.geom) {
                    let dx = (x as f64 - sx as f64) * 2.0;
                    let dy = (y as f64 - sy as f64) * 4.0;
                    let (de, dn) = (-dx / g.sx(), dy / g.sy());
                    self.center = Projection::new(start).inverse(de, dn);
                    self.follow = false;
                }
            }
            MouseEventKind::Up(_) => self.drag = None,
            _ => {}
        }
    }

    /// Settings worth keeping between runs.
    pub fn config_to_save(&self) -> Config {
        let mut c = self.cfg.clone();
        c.range_nm = self.range;
        c
    }
}

/// A short range: feet-free metres under a mile, else NM.
pub fn fmt_short_range(nm: f64) -> String {
    if nm < 1.0 { format!("{:.0}M", nm * 1852.0) } else { format!("{nm:.1}NM") }
}

/// "FL320", "4500FT", "GND".
pub fn alt_text(alt: Option<i32>, ground: bool) -> String {
    if ground {
        return "GND".into();
    }
    match alt {
        Some(a) if a >= 18_000 => format!("FL{:03}", (a + 50) / 100),
        Some(a) => format!("{}FT", a.max(0)),
        None => "ALT?".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feed::{Altitude, Contact};

    fn app() -> App {
        let mut cfg = Config::default();
        cfg.home = Some(Home { lat: 40.0, lon: -100.0, label: "Test".into() });
        cfg.intro = false;
        cfg.theme = "phosphor".into();
        let map = crate::mapdata::load().unwrap();
        let mut a = App::new(cfg, map, false, 1000.0, None);
        // Never touch the real sightings log from a test.
        a.recorder.write = false;
        a.recorder.read = false;
        a
    }

    #[test]
    fn lost_contacts_leave_a_ghost_that_fades_away() {
        let mut a = app();
        let home = a.home;
        a.on_snapshot(snap(vec![contact("gone", geo::destination(home, 90.0, 30.0), 1000.0)]));
        a.update(0.0, 1000.0);
        assert_eq!(a.visible.len(), 1);
        let t = 1000.0 + crate::tracks::DROP_AFTER_S + 2.0;
        a.update(0.0, t);
        assert!(a.visible.is_empty());
        assert_eq!(a.ghosts.len(), 1);
        assert_eq!(a.ghosts[0].ident, "GONE");
        a.update(0.0, t + GHOST_S + 2.0);
        assert!(a.ghosts.is_empty(), "ghosts fade out");
    }

    #[test]
    fn notable_aircraft_raise_a_rare_alert_once() {
        let mut a = app();
        let home = a.home;
        let mut c = contact("adfeb7", geo::destination(home, 0.0, 60.0), 1000.0);
        c.icao_type = Some("E4".into());
        a.on_snapshot(snap(vec![]));
        a.on_snapshot(snap(vec![c.clone()]));
        a.update(0.0, 1000.0);
        a.update(0.0, 1000.5);
        let rare = a.log.iter().filter(|l| l.kind == EvKind::Notable).count();
        assert_eq!(rare, 1, "{:?}", a.log.iter().map(|l| &l.text).collect::<Vec<_>>());
        assert!(a.top.first().is_some_and(|t| t.hex == "adfeb7"));
    }

    fn contact(hex: &str, pos: LatLon, t: f64) -> Contact {
        let mut c = Contact::blank(hex);
        c.pos = Some(pos);
        c.pos_time = t;
        c.seen_time = t;
        c.gs = Some(300.0);
        c.track = Some(180.0);
        c.alt = Some(Altitude::Feet(20000));
        c.callsign = Some(hex.to_uppercase());
        c
    }

    fn snap(cs: Vec<Contact>) -> Snapshot {
        Snapshot { contacts: cs, statuses: vec![], at: 0.0, covers: &[crate::feed::Domain::Air, crate::feed::Domain::Sea] }
    }

    fn key(c: KeyCode) -> Event {
        Event::Key(KeyEvent::new(c, KeyModifiers::NONE))
    }

    #[test]
    fn zoom_walks_the_range_steps() {
        let mut a = app();
        a.range = 100.0;
        a.zoom(true);
        assert_eq!(a.range, 75.0);
        a.zoom(false);
        a.zoom(false);
        assert_eq!(a.range, 150.0);
        a.range = 5000.0;
        a.zoom(false);
        assert_eq!(a.range, 5000.0, "stops at the widest");
        a.range = 2.0;
        a.zoom(true);
        assert_eq!(a.range, 2.0, "stops at the closest");
    }

    #[test]
    fn only_tracks_in_scope_are_listed_nearest_first() {
        let mut a = app();
        let home = a.home;
        a.on_snapshot(snap(vec![
            contact("far", geo::destination(home, 90.0, 500.0), 1000.0),
            contact("b", geo::destination(home, 0.0, 60.0), 1000.0),
            contact("a", geo::destination(home, 200.0, 20.0), 1000.0),
        ]));
        a.update(0.0, 1000.0);
        let hexes: Vec<&str> = a.visible.iter().map(|v| v.hex.as_str()).collect();
        assert_eq!(hexes, vec!["a", "b"]);
        a.on_event(key(KeyCode::Tab));
        assert_eq!(a.selected.as_deref(), Some("a"));
        a.on_event(key(KeyCode::Tab));
        assert_eq!(a.selected.as_deref(), Some("b"));
        a.on_event(key(KeyCode::Tab));
        assert_eq!(a.selected.as_deref(), Some("a"), "wraps");
    }

    #[test]
    fn the_sweep_paints_targets_as_it_passes() {
        let mut a = app();
        let home = a.home;
        a.on_snapshot(snap(vec![contact("e", geo::destination(home, 90.0, 30.0), 1000.0)]));
        a.sweep_angle = 0.0;
        a.update(0.5, 1000.5); // 45 degrees of a 4 s sweep: not there yet
        assert!(a.tracks.get("e").unwrap().painted.is_none());
        a.update(0.6, 1001.1); // past 90 (the target has drifted a hair south)
        let p = a.tracks.get("e").unwrap().painted.expect("painted");
        assert_eq!(p.t, 1001.1);
    }

    #[test]
    fn traffic_already_close_at_start_is_not_an_alert() {
        let mut a = app();
        let home = a.home;
        a.on_snapshot(snap(vec![contact("x", geo::destination(home, 0.0, 10.0), 1000.0)]));
        a.update(0.0, 1000.0);
        assert!(a.banner.is_none());
        assert!(a.log.iter().any(|l| l.text.contains("ALREADY INSIDE")));
    }

    #[test]
    fn close_traffic_raises_one_alert_until_it_leaves() {
        let mut a = app();
        let home = a.home;
        a.on_snapshot(snap(vec![contact("y", geo::destination(home, 90.0, 80.0), 1000.0)]));
        a.update(0.0, 1000.0);
        a.on_snapshot(snap(vec![contact("y", geo::destination(home, 90.0, 80.0), 1005.0), contact("x", geo::destination(home, 0.0, 10.0), 1005.0)]));
        a.update(0.0, 1005.0);
        assert!(a.banner.as_ref().is_some_and(|b| b.kind == EvKind::Close && b.text.contains("INBOUND")), "south-bound from the north is inbound");
        let n = a.log.iter().filter(|l| l.kind == EvKind::Close).count();
        a.update(0.05, 1000.05);
        assert_eq!(a.log.iter().filter(|l| l.kind == EvKind::Close).count(), n, "no repeat");
    }

    #[test]
    fn emergency_squawks_alert() {
        let mut a = app();
        let home = a.home;
        let mut c = contact("sq", geo::destination(home, 45.0, 80.0), 1000.0);
        c.squawk = Some("7700".into());
        a.on_snapshot(snap(vec![c]));
        a.update(0.0, 1000.0);
        assert!(a.log.iter().any(|l| l.kind == EvKind::Emergency && l.text.contains("7700")));
    }

    #[test]
    fn typing_at_a_prompt_is_text_not_commands() {
        let mut a = app();
        a.on_event(key(KeyCode::Char('/')));
        for c in "qk35".chars() {
            a.on_event(key(KeyCode::Char(c)));
        }
        assert!(!a.quit);
        a.on_event(key(KeyCode::Enter));
        assert_eq!(a.filter.as_deref(), Some("qk35"));
        a.on_event(key(KeyCode::Esc));
        assert_eq!(a.filter, None, "esc clears the filter");
    }

    #[test]
    fn layer_menu_toggles_by_number() {
        let mut a = app();
        a.on_event(key(KeyCode::Char('m')));
        assert_eq!(a.overlay, Overlay::Layers);
        a.on_event(key(KeyCode::Char('3')));
        assert!(!a.cfg.layers.states);
        a.on_event(key(KeyCode::Esc));
        assert_eq!(a.overlay, Overlay::None);
    }

    #[test]
    fn altitude_text() {
        assert_eq!(alt_text(Some(31975), false), "FL320");
        assert_eq!(alt_text(Some(4500), false), "4500FT");
        assert_eq!(alt_text(Some(-40), false), "0FT");
        assert_eq!(alt_text(None, true), "GND");
        assert_eq!(alt_text(None, false), "ALT?");
    }
}
