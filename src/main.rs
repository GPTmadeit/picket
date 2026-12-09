//! picket: an old-school radar scope in the terminal, tracking military aircraft and ships
//! around you.

mod app;
mod bar;
mod behavior;
mod ble;
mod config;
mod cot;
mod demo;
mod drones;
mod export;
mod feed;
mod geo;
mod geocode;
mod link;
mod local;
mod mapdata;
mod mgrs;
mod milinfo;
mod naval;
mod osint;
mod nmea;
mod odid;
mod rank;
mod replay;
mod scope;
mod ships;
mod sightings;
mod stats;
mod theme;
mod tracks;
mod ui;
mod update;
mod watch;
mod ws;

use anyhow::{Context, Result, bail};
use app::{App, Msg};
use clap::{Parser, Subcommand};
use config::{Config, Home};
use feed::FeedId;
use ratatui::crossterm::{event, execute};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[derive(Parser)]
#[command(name = "picket", version, about = "An old-school radar scope for your terminal that tracks military aircraft and ships around you")]
struct Cli {
    /// Your area of operations: an address, a town, or "lat, lon". Saved for next time.
    #[arg(long, global = true, value_name = "PLACE")]
    at: Option<String>,
    /// Scope radius in nautical miles
    #[arg(long, global = true, value_name = "NM")]
    range: Option<f64>,
    /// auto, omarchy, phosphor, amber, sonar or nightops
    #[arg(long, global = true)]
    theme: Option<String>,
    /// Skip the start-up screen
    #[arg(long, global = true)]
    no_intro: bool,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Open the scope with invented traffic (for when the sky is quiet)
    Demo,
    /// Print the military aircraft and ships in range and exit
    List {
        /// JSON instead of a table
        #[arg(long)]
        json: bool,
        /// Seconds to listen to AIS for ships (moored ships only report every few minutes)
        #[arg(long, default_value_t = 20, value_name = "S")]
        listen: u64,
    },
    /// Run without the screen: log sightings and announce alerts (desktop notifications too)
    Watch {
        /// Also announce every new contact in range, not just alerts
        #[arg(long)]
        all: bool,
        /// Print only, no desktop notifications
        #[arg(long)]
        no_notify: bool,
        /// Linux: install and start it as a systemd user service that runs whenever you're logged in
        #[arg(long, conflicts_with = "uninstall")]
        install: bool,
        /// Linux: stop and remove that service
        #[arg(long)]
        uninstall: bool,
    },
    /// Stream what's in range as JSON lines for a desktop bar (the Omarchy plugin in omarchy/)
    Bar {
        /// Invented traffic, for trying the panel out
        #[arg(long)]
        demo: bool,
        /// Seconds between state lines
        #[arg(long, default_value_t = 2.0, value_name = "S")]
        every: f64,
        /// Omarchy: install the bar plugin and put picket on the bar, next to the clock
        #[arg(long, conflicts_with = "uninstall")]
        install: bool,
        /// Omarchy: take it off the bar and remove the plugin
        #[arg(long)]
        uninstall: bool,
    },
    /// Show what came within range: the sightings log kept by the scope and `picket watch`
    Log {
        /// How far back to look
        #[arg(long, default_value_t = 24.0, value_name = "H")]
        hours: f64,
        /// Most notable first instead of newest first
        #[arg(long)]
        top: bool,
        #[arg(long)]
        json: bool,
    },
    /// What the sightings log says: busiest hours and days, top types, flags and callsigns
    Stats {
        /// How many days back
        #[arg(long, default_value_t = 30.0, value_name = "D")]
        days: f64,
    },
    /// Save your free aisstream.io key, which turns on ships worldwide (no key: show how to get one)
    AisKey {
        /// The key; "none" removes the saved one
        key: Option<String>,
    },
    /// Write the recorded tracks near you to KML (Google Earth), GeoJSON (QGIS) and CSV
    Export {
        /// How far back to look
        #[arg(long, default_value_t = 24.0, value_name = "H")]
        hours: f64,
        /// kml, geojson, csv or all (comma-separate several)
        #[arg(long, default_value = "all")]
        format: String,
        /// Folder to write into (default: picket's state folder, exports/)
        #[arg(long, value_name = "DIR")]
        out: Option<std::path::PathBuf>,
    },
    /// Contacts to be told about wherever in the world they turn up
    Watchlist {
        #[command(subcommand)]
        what: Option<WatchCmd>,
    },
    /// Check your own receivers (ADS-B, AIS, Remote ID) and what they're hearing
    Sources {
        /// How long to listen
        #[arg(long, default_value_t = 10, value_name = "S")]
        seconds: u64,
    },
    /// Update to the latest release on GitHub
    Update {
        /// Only say whether there is one
        #[arg(long)]
        check: bool,
    },
    /// Render frames to a file, for screenshots and testing
    #[command(hide = true)]
    Render {
        #[arg(long, default_value = "160x48")]
        size: String,
        /// Seconds of simulated time to run first
        #[arg(long, default_value_t = 20.0)]
        seconds: f64,
        /// Use the live feeds instead of the simulator
        #[arg(long)]
        live: bool,
        /// Select the nth track in range
        #[arg(long)]
        select: Option<usize>,
        /// Show an overlay: help, layers, goto, intro, notable, stats, replay, lookup
        #[arg(long)]
        overlay: Option<String>,
        /// Physical width/height of one dot
        #[arg(long, default_value_t = 0.93)]
        aspect: f64,
        #[arg(long)]
        open: bool,
        /// Time this many frames and report the cost instead of writing a picture
        #[arg(long)]
        bench: Option<usize>,
        #[arg(long)]
        out: std::path::PathBuf,
    },
}

#[derive(Subcommand)]
enum WatchCmd {
    /// Add an address, callsign, registration, MMSI, ship name or drone serial (* is a wildcard)
    Add { entries: Vec<String> },
    /// Take entries off
    Rm { entries: Vec<String> },
    /// Show the list
    Ls,
}

fn resolve_place(q: &str) -> Result<geocode::Place> {
    if geocode::parse_coords(q).is_none() {
        eprintln!("looking up {q:?} on OpenStreetMap…");
    }
    geocode::resolve(q)
}

fn dot_aspect(cfg: &Config) -> f64 {
    if let Some(a) = cfg.cell_aspect {
        return a * 2.0;
    }
    match ratatui::crossterm::terminal::window_size() {
        Ok(ws) if ws.width > 0 && ws.height > 0 && ws.columns > 0 && ws.rows > 0 => {
            let cw = ws.width as f64 / ws.columns as f64;
            let ch = ws.height as f64 / ws.rows as f64;
            (2.0 * cw / ch).clamp(0.5, 1.6)
        }
        _ => 1.0,
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    theme::detect_truecolor();
    let mut cfg = Config::load().unwrap_or_else(|e| {
        eprintln!("{e:#}\nusing default settings for this run");
        Config::default()
    });
    if let Some(q) = &cli.at {
        let p = resolve_place(q)?;
        cfg.home = Some(Home { lat: p.pos.lat, lon: p.pos.lon, label: p.label });
        if !matches!(cli.cmd, Some(Cmd::Render { .. })) {
            cfg.save().context("saving your location")?;
        }
    }
    if let Some(r) = cli.range {
        cfg.range_nm = r;
    }
    if let Some(t) = &cli.theme {
        cfg.theme = t.to_ascii_lowercase();
    }
    cfg.sanitize();
    let intro = cfg.intro && !cli.no_intro;

    match cli.cmd {
        None => run(cfg, false, intro),
        Some(Cmd::Demo) => run(cfg, true, intro),
        Some(Cmd::List { json, listen }) => list(&cfg, json, listen),
        Some(Cmd::AisKey { key }) => cmd_ais_key(cfg, key),
        Some(Cmd::Watch { all, no_notify, install, uninstall }) => {
            if install {
                watch::install(&cfg)
            } else if uninstall {
                watch::uninstall()
            } else {
                cfg.notify &= !no_notify;
                watch::run(cfg, all)
            }
        }
        Some(Cmd::Bar { demo, every, install, uninstall }) => {
            if install {
                bar::install()
            } else if uninstall {
                bar::uninstall()
            } else {
                bar::run(cfg, demo, every)
            }
        }
        Some(Cmd::Log { hours, top, json }) => watch::log(&cfg, hours.max(0.1), top, json),
        Some(Cmd::Stats { days }) => {
            stats::print(&cfg, days.clamp(1.0, 365.0));
            Ok(())
        }
        Some(Cmd::Update { check }) => cmd_update(check),
        Some(Cmd::Export { hours, format, out }) => cmd_export(hours, &format, out),
        Some(Cmd::Watchlist { what }) => cmd_watchlist(cfg, what),
        Some(Cmd::Sources { seconds }) => cmd_sources(&cfg, seconds),
        Some(Cmd::Render { size, seconds, live, select, overlay, aspect, open, bench, out }) => {
            cfg.open_scope = open;
            render(cfg, &size, seconds, live, select, overlay.as_deref(), aspect, bench, &out)
        }
    }
}

fn cmd_export(hours: f64, format: &str, out: Option<std::path::PathBuf>) -> Result<()> {
    let t = now();
    let trails = sightings::trails_since(t - hours.max(0.1) * 3600.0);
    let items = export::from_trails(&trails);
    if items.is_empty() {
        bail!("nothing recorded in the last {hours} h: the scope and `picket watch` record tracks that come within log_radius_nm of you");
    }
    let dir = out.or_else(export::default_dir).context("no folder to write into; pass --out")?;
    let files = export::write(&items, &dir, format, &format!("picket, last {hours} h"), t)?;
    for f in files {
        println!("{}", f.display());
    }
    eprintln!("{} tracks. These hold positions near you: think before sharing them.", items.len());
    Ok(())
}

fn cmd_watchlist(mut cfg: Config, what: Option<WatchCmd>) -> Result<()> {
    match what {
        Some(WatchCmd::Add { entries }) => {
            for e in entries {
                let e = e.trim().to_string();
                if !e.is_empty() && !cfg.watchlist.iter().any(|w| w.eq_ignore_ascii_case(&e)) {
                    cfg.watchlist.push(e);
                }
            }
            cfg.save()?;
        }
        Some(WatchCmd::Rm { entries }) => {
            cfg.watchlist.retain(|w| !entries.iter().any(|e| e.trim().eq_ignore_ascii_case(w)));
            cfg.save()?;
        }
        Some(WatchCmd::Ls) | None => {}
    }
    if cfg.watchlist.is_empty() {
        println!("The watchlist is empty. Add to it with `picket watchlist add RCH* ae04c5 \"*KUZNETSOV*\"`, or press w on a selected track.");
    } else {
        for w in &cfg.watchlist {
            println!("{w}");
        }
    }
    Ok(())
}

/// Listens to your own receivers for a while and says what each is doing.
fn cmd_sources(cfg: &Config, seconds: u64) -> Result<()> {
    let sdr = &cfg.sdr;
    if sdr.adsb.is_empty() && sdr.ais.is_empty() && sdr.remote_id.is_empty() {
        println!("No receivers set up. Add them to {} like this:\n", config::path().map(|p| p.display().to_string()).unwrap_or_default());
        println!("[sdr]\nadsb = [\"http://127.0.0.1:8080/data/aircraft.json\"]   # or \"sbs://127.0.0.1:30003\"\nais = [\"udp://0.0.0.0:10110\"]\nremote_id = [\"ble\"]   # or \"serial:///dev/ttyACM0\", \"udp://0.0.0.0:4242\", \"cot://239.2.3.1:6969\"");
        return Ok(());
    }
    let (tx, rx) = mpsc::channel::<feed::Snapshot>();
    let stop = Arc::new(AtomicBool::new(false));
    // Only your own receivers: no network feeds.
    let mut local = cfg.clone();
    local.ship_feeds.clear();
    let (shared, errors) = start_sources(&local, &stop, &tx, |s| s);
    if let Some(sh) = &shared
        && let Ok(mut w) = sh.lock()
    {
        w.view = None;
    }
    for e in &errors {
        eprintln!("config: {e}");
    }
    eprintln!("listening for {seconds} s…");
    let until = Instant::now() + Duration::from_secs(seconds.max(2));
    let mut last: std::collections::BTreeMap<&'static str, (feed::FeedStatus, Vec<feed::Contact>)> = Default::default();
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if let Ok(s) = rx.recv_timeout(left) {
            for st in s.statuses {
                let mine: Vec<feed::Contact> = s.contacts.iter().filter(|c| c.feeds & st.id.bit() != 0).cloned().collect();
                if let Some(a) = &st.alarm {
                    println!("WARNING: {a}");
                }
                last.insert(st.id.name(), (st, mine));
            }
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    for (name, (st, contacts)) in &last {
        let state = if st.ok { "OK".to_string() } else { format!("DOWN ({})", st.error.clone().unwrap_or_default()) };
        println!("{name:<10} {state}  {} kept · {}", st.count, st.detail.clone().unwrap_or_default());
        for c in contacts.iter().take(15) {
            let pos = c.pos.map(|p| if cfg.mask_position { "(masked)".to_string() } else { geo::fmt_dm(p) }).unwrap_or_default();
            println!("    {:<20} {:<12} {pos}", c.ident(), c.desc.clone().or_else(|| c.icao_type.clone()).unwrap_or_default().chars().take(12).collect::<String>());
        }
    }
    if last.is_empty() {
        println!("nothing heard from any receiver");
    }
    Ok(())
}

fn feeds_of(cfg: &Config) -> Vec<FeedId> {
    let v: Vec<FeedId> = cfg.feeds.iter().filter_map(|f| FeedId::from_name(f)).filter(|f| !f.is_sea() && !f.is_local()).collect();
    if v.is_empty() { FeedId::ALL.to_vec() } else { v }
}

/// Starts the ship feeds (when asked for, or when there's an AIS receiver) and your own ADS-B
/// and Remote ID receivers. Returns the ship thread's settings, and what's wrong in the config.
fn start_sources<M: Send + 'static>(cfg: &Config, stop: &Arc<AtomicBool>, tx: &mpsc::Sender<M>, wrap: fn(feed::Snapshot) -> M) -> (Option<ships::Shared>, Vec<String>) {
    let mut errors = vec![];
    let sea = ship_feeds_of(cfg);
    let mut link = None;
    if !sea.is_empty() || !cfg.sdr.ais.is_empty() {
        // The key goes in before the thread starts, or its first look finds none and says so.
        let shared: ships::Shared = Default::default();
        if let Ok(mut w) = shared.lock() {
            *w = ships::Wanted { key: cfg.ais_key(), view: None, world: cfg.ais_area == "world" };
        }
        errors.extend(ships::spawn(shared.clone(), sea, &cfg.sdr.ais, stop.clone(), tx.clone(), wrap));
        link = Some(shared);
    }
    if !cfg.sdr.adsb.is_empty() {
        errors.extend(local::spawn(&cfg.sdr.adsb, stop.clone(), tx.clone(), wrap));
    }
    if !cfg.sdr.remote_id.is_empty() {
        errors.extend(drones::spawn(&cfg.sdr.remote_id, stop.clone(), tx.clone(), wrap));
    }
    (link, errors)
}

/// The ship feeds asked for (none, if the list is empty).
fn ship_feeds_of(cfg: &Config) -> Vec<FeedId> {
    cfg.ship_feeds.iter().filter_map(|f| FeedId::from_name(f)).filter(|f| f.is_sea()).collect()
}

/// The terminal, with output gathered into one write per frame.
type Term = ratatui::Terminal<ratatui::backend::CrosstermBackend<std::io::BufWriter<std::io::Stdout>>>;

fn stop_terminal() {
    use ratatui::crossterm::terminal;
    let mut out = std::io::stdout();
    let _ = execute!(out, event::DisableMouseCapture, event::DisableFocusChange, event::DisableBracketedPaste, terminal::LeaveAlternateScreen, ratatui::crossterm::cursor::Show);
    let _ = terminal::disable_raw_mode();
}

fn start_terminal() -> Result<Term> {
    use ratatui::crossterm::terminal;
    // Hand the terminal back in a usable state even if something panics.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        stop_terminal();
        default_hook(info);
    }));
    terminal::enable_raw_mode()?;
    let mut out = std::io::stdout();
    execute!(out, terminal::EnterAlternateScreen, event::EnableMouseCapture, event::EnableFocusChange, event::EnableBracketedPaste)?;
    let backend = ratatui::backend::CrosstermBackend::new(std::io::BufWriter::with_capacity(1 << 17, std::io::stdout()));
    let mut term = ratatui::Terminal::new(backend)?;
    term.clear()?;
    Ok(term)
}

fn run(mut cfg: Config, demo: bool, intro: bool) -> Result<()> {
    let map = mapdata::load()?;
    // The demo flies round Colorado Springs unless you've set somewhere; that's never saved as yours.
    let saved_home = cfg.home.clone();
    if demo && cfg.home.is_none() {
        cfg.home = Some(Home { lat: 38.8, lon: -104.7, label: "Colorado Springs, CO".into() });
    }
    let (tx, rx) = mpsc::channel::<Msg>();
    let stop = Arc::new(AtomicBool::new(false));
    let mut ship_link = None;
    let mut source_errors = vec![];
    if !demo {
        feed::spawn(feeds_of(&cfg), Duration::from_secs_f64(cfg.poll_seconds), stop.clone(), tx.clone(), Msg::Snapshot);
        (ship_link, source_errors) = start_sources(&cfg, &stop, &tx, Msg::Snapshot);
    }
    if cfg.check_updates {
        let tx = tx.clone();
        std::thread::spawn(move || {
            if let Ok(Some(u)) = update::check() {
                let _ = tx.send(Msg::Update(u.version));
            }
        });
    }
    if !demo {
        sightings::compact(now());
        sightings::compact_trails(now());
    }
    let aspect = dot_aspect(&cfg);
    let mut app = App::new(cfg, map, demo, now(), Some(tx));
    app.dot_aspect = aspect;
    app.ships = ship_link;
    app.push_ship_settings();
    for e in source_errors {
        app.push_log(now(), app::EvKind::Warn, e.to_uppercase());
    }
    if !intro && matches!(app.overlay, app::Overlay::Intro { .. }) {
        app.overlay = app::Overlay::None;
    }

    let mut term = start_terminal().context("starting the terminal UI")?;
    let result = event_loop(&mut term, &mut app, rx);
    stop_terminal();
    app.finish();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut keep = app.config_to_save();
    if !app.home_changed {
        keep.home = saved_home;
    }
    // `picket ais-key` and `picket watchlist` may have changed things while this scope was
    // open: keep theirs unless this run changed the same thing.
    if let Ok(disk) = Config::load() {
        if !app.key_changed {
            keep.aisstream_key = disk.aisstream_key;
        }
        if !app.watch_changed {
            keep.watchlist = disk.watchlist;
        }
    }
    if let Err(e) = keep.save() {
        eprintln!("couldn't save settings: {e:#}");
    }
    result
}

fn event_loop(term: &mut Term, app: &mut App, rx: mpsc::Receiver<Msg>) -> Result<()> {
    let mut last = Instant::now();
    let mut next_frame = Instant::now();
    let mut next_demo = 0.0;
    while !app.quit {
        // Nothing moves between feed updates without the sweep, so redraw less often then.
        let fps = if !app.focused {
            6
        } else if !app.cfg.sweep && app.range_shown == app.range {
            8
        } else {
            app.cfg.fps
        };
        let wait = next_frame.saturating_duration_since(Instant::now());
        if event::poll(wait)? {
            loop {
                let ev = event::read()?;
                if let event::Event::Resize(..) = ev {
                    app.dot_aspect = dot_aspect(&app.cfg);
                }
                app.on_event(ev);
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        while let Ok(m) = rx.try_recv() {
            app.on_msg(m);
        }
        let t = now();
        if app.demo && t >= next_demo {
            next_demo = t + 2.0;
            app.on_msg(Msg::Snapshot(demo::snapshot(app.home, t)));
        }
        if let app::Overlay::Intro { start } = app.overlay
            && t - start > 2.6
        {
            app.overlay = app::Overlay::None;
        }
        if Instant::now() >= next_frame {
            let n = Instant::now();
            let dt = (n - last).as_secs_f64().min(1.0);
            last = n;
            app.update(dt, t);
            term.draw(|f| ui::draw(f, app))?;
            if std::mem::take(&mut app.bell_pending) {
                let mut out = std::io::stdout();
                let _ = out.write_all(b"\x07");
                let _ = out.flush();
            }
            next_frame = n + Duration::from_secs_f64(1.0 / fps as f64);
        }
    }
    Ok(())
}

fn fetch_once(cfg: &Config) -> Result<feed::Snapshot> {
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    feed::spawn(feeds_of(cfg), Duration::from_secs(3600), stop.clone(), tx, |s| s);
    let snap = rx.recv_timeout(Duration::from_secs(30)).context("no answer from the feeds")?;
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    if snap.statuses.iter().all(|s| !s.ok) {
        let why: Vec<String> = snap.statuses.iter().map(|s| format!("{}: {}", s.id.name(), s.error.clone().unwrap_or_default())).collect();
        bail!("every feed failed ({})", why.join("; "));
    }
    Ok(snap)
}

/// Listens to the ship feeds for a while and returns the last word on military ships.
fn collect_ships(cfg: &Config, home: geo::LatLon, seconds: u64) -> Option<feed::Snapshot> {
    collect_ships_until(cfg, home, seconds, |_| false)
}

/// Like `collect_ships`, but stops early once `done` says the latest snapshot settles it.
fn collect_ships_until(cfg: &Config, home: geo::LatLon, seconds: u64, done: impl Fn(&feed::Snapshot) -> bool) -> Option<feed::Snapshot> {
    let sea = ship_feeds_of(cfg);
    if sea.is_empty() || seconds == 0 {
        return None;
    }
    let shared: ships::Shared = Default::default();
    if let Ok(mut w) = shared.lock() {
        *w = ships::Wanted { key: cfg.ais_key(), view: Some((home, cfg.range_nm)), world: cfg.ais_area == "world" };
    }
    let (tx, rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    ships::spawn(shared, sea, &cfg.sdr.ais, stop.clone(), tx, |s| s);
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut last = None;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(left) {
            Ok(s) => {
                let settled = done(&s);
                last = Some(s);
                if settled {
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => break,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    last
}

fn list(cfg: &Config, json: bool, listen: u64) -> Result<()> {
    let Some(h) = &cfg.home else {
        bail!("no location yet: run `picket --at \"your town\" list`, or start picket once and set it");
    };
    let home = geo::LatLon::new(h.lat, h.lon);
    let sea_wanted = !ship_feeds_of(cfg).is_empty() && listen > 0;
    let ship_thread = {
        let cfg = cfg.clone();
        std::thread::spawn(move || collect_ships(&cfg, home, listen))
    };
    if sea_wanted && !json {
        eprintln!("listening to AIS for {listen} s for ships…");
    }
    let snap = fetch_once(cfg)?;
    let sea = ship_thread.join().ok().flatten();
    let t = now();
    let mut contacts: Vec<&feed::Contact> = snap.contacts.iter().collect();
    if let Some(s) = &sea {
        contacts.extend(s.contacts.iter());
    }
    let mut rows = vec![];
    let mut outside = vec![];
    for c in contacts {
        let Some(p) = c.pos else { continue };
        let (r, b) = geo::range_bearing(home, p);
        if r <= cfg.range_nm {
            rows.push((r, b, c));
        } else {
            outside.push((r, b, c));
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    outside.sort_by(|a, b| a.0.total_cmp(&b.0));
    let role_of = |c: &feed::Contact| match &c.ship {
        Some(s) => s.role,
        None => milinfo::classify(c.icao_type.as_deref(), c.desc.as_deref(), c.category.as_deref()).role,
    };
    if json {
        let v: Vec<serde_json::Value> = rows
            .iter()
            .map(|(r, b, c)| {
                let mut o = serde_json::json!({
                    "kind": c.domain.code().to_ascii_lowercase(),
                    "callsign": c.callsign, "type": c.icao_type, "description": c.desc, "operator": c.operator,
                    "ground_speed_kt": c.gs, "track_deg": c.track, "lat": c.pos.map(|p| p.lat), "lon": c.pos.map(|p| p.lon),
                    "range_nm": (r * 10.0).round() / 10.0, "bearing_deg": b.round(), "position_age_s": (t - c.pos_time).max(0.0).round(),
                    "role": role_of(c).code(),
                });
                match &c.ship {
                    Some(s) => {
                        o["name"] = serde_json::json!(c.callsign);
                        o["mmsi"] = serde_json::json!(s.mmsi);
                        o["radio_callsign"] = serde_json::json!(c.reg);
                        o["ais_ship_type"] = serde_json::json!(s.ship_type);
                        o["imo"] = serde_json::json!(s.imo);
                        o["destination"] = serde_json::json!(s.dest);
                        o["nav_status"] = serde_json::json!(s.nav_status.and_then(naval::nav_status_text));
                        o["length_m"] = serde_json::json!(s.length_m);
                        o["heading_deg"] = serde_json::json!(s.heading);
                        o["flag"] = serde_json::json!(naval::country_of_mmsi(s.mmsi));
                    }
                    None => {
                        o["hex"] = serde_json::json!(c.hex);
                        o["registration"] = serde_json::json!(c.reg);
                        o["squawk"] = serde_json::json!(c.squawk);
                        o["altitude_ft"] = serde_json::json!(match c.alt { Some(feed::Altitude::Feet(a)) => Some(a), Some(feed::Altitude::Ground) => Some(0), None => None });
                        o["on_ground"] = serde_json::json!(c.alt == Some(feed::Altitude::Ground));
                    }
                }
                o
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let world = snap.contacts.iter().filter(|c| c.pos.is_some()).count();
    let (air_n, sea_n) = (rows.iter().filter(|r| !r.2.is_sea()).count(), rows.iter().filter(|r| r.2.is_sea()).count());
    let sea_note = match &sea {
        Some(s) => {
            let held = s.contacts.len();
            let why: Vec<String> = s.statuses.iter().filter(|st| !st.ok && !st.idle).map(|st| format!("{}: {}", st.id.name(), st.error.clone().unwrap_or_default())).collect();
            let mut note = format!(", {sea_n} ships ({held} military ships heard in {listen} s)");
            if why.iter().any(|w| w.contains(ships::NO_KEY)) {
                note.push_str("; ships outside the Baltic need a free aisstream.io key (`picket ais-key`)");
            } else if !why.is_empty() {
                note.push_str(&format!("; {}", why.join("; ")));
            }
            // Say how the link went, so "no military ships" can't be mistaken for "no data".
            for st in s.statuses.iter().filter(|st| st.ok && !st.idle) {
                if let Some(d) = &st.detail {
                    note.push_str(&format!("; {}: {d}", st.id.name()));
                }
            }
            note
        }
        None => String::new(),
    };
    println!("{air_n} military aircraft within {} NM of {} ({world} worldwide){sea_note}", scope::fmt_nm(cfg.range_nm), h.label);
    let mut best: Vec<(u32, &str, &feed::Contact, f64)> = outside
        .iter()
        .chain(rows.iter())
        .filter_map(|(r, _, c)| {
            if c.is_sea() {
                return None;
            }
            let n = milinfo::notable(c.icao_type.as_deref(), c.callsign.as_deref(), &c.hex)?;
            Some((rank::notable_weight(n), n, *c, *r))
        })
        .collect();
    best.sort_by(|a, b| b.0.cmp(&a.0).then(a.3.total_cmp(&b.3)));
    if !best.is_empty() {
        let parts: Vec<String> = best.iter().take(5).map(|(_, n, c, r)| format!("{n} {} {:.0} NM", c.ident(), r)).collect();
        println!("notable up now: {}", parts.join(" · "));
    }
    if rows.is_empty() {
        if let Some((r, b, c)) = outside.first() {
            let what = c.icao_type.clone().unwrap_or_else(|| role_of(c).code().into());
            println!("nearest: {} {what} {:03.0}° {:.0} NM", c.ident(), b, r);
        }
        let mut regions = [0usize; 7];
        for c in &snap.contacts {
            if let Some(p) = c.pos {
                regions[app::region_of(p)] += 1;
            }
        }
        let parts: Vec<String> = app::REGIONS.iter().zip(regions).map(|(n, k)| format!("{n} {k}")).collect();
        println!("military aircraft up now: {}", parts.join(" · "));
        return Ok(());
    }
    println!("{:<14} {:<5} {:<4} {:>6} {:>4} {:>4} {:>6}  {:<9} {:<10} DESCRIPTION", "CALLSIGN/NAME", "TYPE", "ROLE", "ALT", "GS", "BRG", "RNG", "HEX/MMSI", "REG/CALL");
    for (r, b, c) in rows {
        let role = role_of(c);
        let (typ, alt, id, desc) = match &c.ship {
            Some(s) => {
                let state = s.nav_status.and_then(naval::nav_status_text).unwrap_or("");
                let mut d = c.operator.clone().unwrap_or_else(|| c.desc.clone().unwrap_or_default());
                if let Some(dest) = &s.dest {
                    d.push_str(&format!(" → {dest}"));
                }
                if !state.is_empty() {
                    d.push_str(&format!(" ({})", state.to_lowercase()));
                }
                ("SHIP".to_string(), naval::nav_status_short(s.nav_status, c.gs).to_string(), s.mmsi.to_string(), d)
            }
            None => (
                c.icao_type.clone().unwrap_or("-".into()),
                app::alt_text(match c.alt { Some(feed::Altitude::Feet(a)) => Some(a), _ => None }, c.alt == Some(feed::Altitude::Ground)),
                c.hex.to_uppercase(),
                c.desc.clone().unwrap_or_default(),
            ),
        };
        println!(
            "{:<14} {:<5} {:<4} {:>6} {:>4} {:>4} {:>6}  {:<9} {:<10} {}",
            c.callsign.clone().unwrap_or("-".into()).chars().take(14).collect::<String>(),
            typ,
            role.code(),
            alt,
            c.gs.map(|g| format!("{g:.0}")).unwrap_or("-".into()),
            format!("{b:03.0}"),
            format!("{r:.1}"),
            id,
            c.reg.clone().unwrap_or("-".into()),
            desc
        );
    }
    Ok(())
}

fn cmd_ais_key(mut cfg: Config, key: Option<String>) -> Result<()> {
    let Some(k) = key.map(|k| k.trim().to_string()) else {
        match cfg.ais_key() {
            Some(k) => println!("an aisstream.io key is set (…{}); ships are on", k.chars().rev().take(4).collect::<String>().chars().rev().collect::<String>()),
            None => println!("no aisstream.io key yet, so ships are limited to the Baltic (Digitraffic)."),
        }
        println!("\nTo see military ships worldwide, get a free key:");
        println!("  1. go to https://aisstream.io and sign in (GitHub)");
        println!("  2. open API Keys and create one");
        println!("  3. run `picket ais-key YOUR_KEY` (or press `a` in the scope and paste it)");
        println!("\nThe key is kept only in {}.", config::path().map(|p| p.display().to_string()).unwrap_or_else(|| "your picket settings".into()));
        println!("aisstream.io is sent the key and a box of whole 10-degree squares around what you look at, never your position.");
        return Ok(());
    };
    // Settings on disk, not the ones adjusted by this run's flags.
    let mut disk = Config::load().unwrap_or_else(|_| cfg.clone());
    if k.eq_ignore_ascii_case("none") || k.is_empty() {
        disk.aisstream_key = None;
        disk.save()?;
        println!("aisstream.io key removed");
        return Ok(());
    }
    if !(16..=128).contains(&k.len()) || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        bail!("that doesn't look like an aisstream.io key (letters and digits, about 40 of them)");
    }
    disk.aisstream_key = Some(k.clone());
    disk.save()?;
    cfg.aisstream_key = Some(k);
    println!("saved. Checking it with aisstream.io (this can take a minute when it's busy)…");
    let home = cfg.home.as_ref().map(|h| geo::LatLon::new(h.lat, h.lon)).unwrap_or(app::CONUS);
    let mut probe = cfg.clone();
    probe.ship_feeds = vec!["aisstream".into()];
    // Done a few seconds after messages start (so some ships get named), 20 s into a quiet
    // connection, or as soon as the key is refused.
    let (up_since, flowing_since) = (std::cell::Cell::new(None::<Instant>), std::cell::Cell::new(None::<Instant>));
    let held = |c: &std::cell::Cell<Option<Instant>>| {
        let t = c.get().unwrap_or_else(Instant::now);
        c.set(Some(t));
        t.elapsed()
    };
    let settled = |s: &feed::Snapshot| {
        let Some(st) = s.statuses.iter().find(|st| st.id == FeedId::AisStream) else { return false };
        if st.ok {
            return (st.last_ok.is_some() && held(&flowing_since) >= Duration::from_secs(8)) || held(&up_since) >= Duration::from_secs(20);
        }
        st.error.as_deref().is_some_and(|e| e.contains("closed the connection") || e.contains("refused"))
    };
    match collect_ships_until(&probe, home, 100, settled) {
        Some(s) => match s.statuses.iter().find(|st| st.id == FeedId::AisStream) {
            Some(st) if st.ok => {
                println!("connected: {}", st.detail.clone().unwrap_or_else(|| "receiving".into()));
                let n = s.contacts.len();
                println!("{n} military ship{} heard so far. Run `picket` to see them, or `picket list`.", if n == 1 { "" } else { "s" });
            }
            Some(st) if st.error.as_deref() == Some(ships::CONNECTING) => {
                println!("aisstream.io hasn't answered yet. It has outages now and then; the key is saved, and picket keeps trying whenever it runs.")
            }
            Some(st) => println!("not connected: {}. The key is saved, and picket keeps trying whenever it runs.", st.error.clone().unwrap_or_else(|| "no reply".into())),
            None => println!("no answer from aisstream.io yet"),
        },
        None => println!("no answer from aisstream.io yet"),
    }
    Ok(())
}

fn cmd_update(check_only: bool) -> Result<()> {
    let current = env!("CARGO_PKG_VERSION");
    match update::check()? {
        None => println!("picket {current} is the latest release"),
        Some(u) if check_only => println!("picket {} is available (you have {current}); run `picket update`", u.version),
        Some(u) => {
            println!("downloading picket {}…", u.version);
            update::install(&u)?;
            println!("updated to {} (was {current})", u.version);
            watch::restart_service_if_installed();
            bar::refresh_plugin_if_installed();
        }
    }
    Ok(())
}

/// Writes a frame as ANSI text: SGR colours plus the cell symbols, one line per row.
pub fn buffer_to_ansi(buf: &ratatui::buffer::Buffer) -> String {
    use ratatui::style::{Color, Modifier};
    let code = |c: Color, fg: bool| -> String {
        let base = if fg { 38 } else { 48 };
        match c {
            Color::Rgb(r, g, b) => format!(";{base};2;{r};{g};{b}"),
            Color::Indexed(i) => format!(";{base};5;{i}"),
            _ => String::new(),
        }
    };
    let a = buf.area;
    let mut s = String::new();
    for y in a.top()..a.bottom() {
        let mut last: Option<(Color, Color, bool)> = None;
        for x in a.left()..a.right() {
            let c = &buf[(x, y)];
            let st = (c.fg, c.bg, c.modifier.contains(Modifier::BOLD));
            if last != Some(st) {
                s.push_str("\x1b[0");
                if st.2 {
                    s.push_str(";1");
                }
                s.push_str(&code(st.0, true));
                s.push_str(&code(st.1, false));
                s.push('m');
                last = Some(st);
            }
            s.push_str(c.symbol());
        }
        s.push_str("\x1b[0m\n");
    }
    s
}

#[allow(clippy::too_many_arguments)]
fn render(mut cfg: Config, size: &str, seconds: f64, live: bool, select: Option<usize>, overlay: Option<&str>, aspect: f64, bench: Option<usize>, out: &std::path::Path) -> Result<()> {
    let (w, h) = size.split_once('x').and_then(|(a, b)| Some((a.parse::<u16>().ok()?, b.parse::<u16>().ok()?))).context("--size is WIDTHxHEIGHT")?;
    if cfg.home.is_none() {
        cfg.home = Some(Home { lat: 38.8, lon: -104.7, label: "Colorado Springs, CO".into() });
    }
    cfg.intro = false;
    let map = mapdata::load()?;
    let start = if live { now() } else { 1_800_000_000.0 };
    let mut app = App::new(cfg.clone(), map, !live, start, None);
    app.recorder.write = false;
    app.recorder.read = live;
    app.dot_aspect = aspect;
    let fps = 20.0;
    let mut t = start;
    let area = ratatui::layout::Rect::new(0, 0, w, h);
    let mut buf = ratatui::buffer::Buffer::empty(area);
    if live {
        app.on_msg(Msg::Snapshot(fetch_once(&cfg)?));
    }
    let mut next_demo = start;
    let steps = (seconds * fps) as usize;
    for i in 0..=steps {
        if !live && t >= next_demo {
            next_demo = t + 2.0;
            app.on_msg(Msg::Snapshot(demo::snapshot(app.home, t)));
        }
        app.update(if i == 0 { 0.0 } else { 1.0 / fps }, t);
        if i == 1 {
            // Draw once early so the scope knows its reach before tracks are filtered.
            buf.reset();
            ui::draw_buf(&mut buf, area, &mut app);
        }
        if let Some(n) = select
            && app.selected.is_none()
            && app.visible.len() > n
        {
            app.selected = Some(app.visible[n].hex.clone());
        }
        t += 1.0 / fps;
    }
    if let Some(frames) = bench {
        let mut prev = ratatui::buffer::Buffer::empty(area);
        let (mut changed, mut spent) = (0usize, Duration::ZERO);
        for _ in 0..frames {
            let t0 = Instant::now();
            app.update(1.0 / 24.0, t);
            buf.reset();
            ui::draw_buf(&mut buf, area, &mut app);
            spent += t0.elapsed();
            changed += prev.diff(&buf).len();
            std::mem::swap(&mut prev, &mut buf);
            t += 1.0 / 24.0;
            if !live && t >= next_demo {
                next_demo = t + 2.0;
                app.on_msg(Msg::Snapshot(demo::snapshot(app.home, t)));
            }
        }
        let ms = spent.as_secs_f64() * 1000.0 / frames as f64;
        let line = format!("{frames} frames at {w}x{h}: {ms:.2} ms each, {} changed cells per frame", changed / frames);
        std::fs::write(out, &line)?;
        eprintln!("{line}");
        return Ok(());
    }
    app.overlay = match overlay {
        Some("help") => app::Overlay::Help,
        Some("layers") => app::Overlay::Layers,
        Some("goto") => app::Overlay::Input { kind: app::InputKind::Goto, text: "Colorado Springs".into(), error: None },
        Some("intro") => app::Overlay::Intro { start: t - 2.2 },
        Some("notable") => app::Overlay::Notable { since: t - 86400.0 },
        Some("stats") => app::Overlay::Stats,
        Some("lookup") => match &app.selected {
            Some(h) => app::Overlay::Lookup { hex: h.clone() },
            None => app::Overlay::None,
        },
        _ => app::Overlay::None,
    };
    if overlay == Some("replay") {
        // Into the replay, a third of the way through the recording, then a few seconds of it.
        app.overlay = app::Overlay::None;
        app.start_replay();
        if let Some(r) = &mut app.replay {
            let span = r.end - r.start;
            r.seek(span / 3.0);
        }
        for _ in 0..20 {
            app.update(1.0 / fps, t);
            buf.reset();
            ui::draw_buf(&mut buf, area, &mut app);
        }
    }
    app.refresh_history(t);
    buf.reset();
    ui::draw_buf(&mut buf, area, &mut app);
    std::fs::write(out, buffer_to_ansi(&buf))?;
    eprintln!("{} tracks in scope, {} in the feed; wrote {}", app.visible.len(), app.tracks.map.len(), out.display());
    Ok(())
}
