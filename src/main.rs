//! picket: an old-school radar scope in the terminal, tracking military aircraft around you.

mod app;
mod config;
mod demo;
mod feed;
mod geo;
mod geocode;
mod mapdata;
mod mgrs;
mod milinfo;
mod scope;
mod theme;
mod tracks;
mod ui;
mod update;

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
#[command(name = "picket", version, about = "An old-school radar scope for your terminal that tracks military aircraft around you")]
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
    /// Print the military aircraft in range and exit
    List {
        /// JSON instead of a table
        #[arg(long)]
        json: bool,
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
        /// Show an overlay: help, layers, goto, intro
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
        Some(Cmd::List { json }) => list(&cfg, json),
        Some(Cmd::Update { check }) => cmd_update(check),
        Some(Cmd::Render { size, seconds, live, select, overlay, aspect, open, bench, out }) => {
            cfg.open_scope = open;
            render(cfg, &size, seconds, live, select, overlay.as_deref(), aspect, bench, &out)
        }
    }
}

fn feeds_of(cfg: &Config) -> Vec<FeedId> {
    let v: Vec<FeedId> = cfg.feeds.iter().filter_map(|f| FeedId::from_name(f)).collect();
    if v.is_empty() { FeedId::ALL.to_vec() } else { v }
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
    if !demo {
        feed::spawn(feeds_of(&cfg), Duration::from_secs_f64(cfg.poll_seconds), stop.clone(), tx.clone(), Msg::Snapshot);
    }
    if cfg.check_updates {
        let tx = tx.clone();
        std::thread::spawn(move || {
            if let Ok(Some(u)) = update::check() {
                let _ = tx.send(Msg::Update(u.version));
            }
        });
    }
    let aspect = dot_aspect(&cfg);
    let mut app = App::new(cfg, map, demo, now(), Some(tx));
    app.dot_aspect = aspect;
    if !intro && matches!(app.overlay, app::Overlay::Intro { .. }) {
        app.overlay = app::Overlay::None;
    }

    let mut term = start_terminal().context("starting the terminal UI")?;
    let result = event_loop(&mut term, &mut app, rx);
    stop_terminal();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut keep = app.config_to_save();
    if !app.home_changed {
        keep.home = saved_home;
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

fn list(cfg: &Config, json: bool) -> Result<()> {
    let Some(h) = &cfg.home else {
        bail!("no location yet: run `picket --at \"your town\" list`, or start picket once and set it");
    };
    let home = geo::LatLon::new(h.lat, h.lon);
    let snap = fetch_once(cfg)?;
    let t = now();
    let mut rows = vec![];
    for c in &snap.contacts {
        let Some(p) = c.pos else { continue };
        let (r, b) = geo::range_bearing(home, p);
        if r <= cfg.range_nm {
            rows.push((r, b, c));
        }
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    if json {
        let v: Vec<serde_json::Value> = rows
            .iter()
            .map(|(r, b, c)| {
                serde_json::json!({
                    "hex": c.hex, "callsign": c.callsign, "registration": c.reg, "type": c.icao_type,
                    "description": c.desc, "operator": c.operator, "squawk": c.squawk,
                    "altitude_ft": match c.alt { Some(feed::Altitude::Feet(a)) => Some(a), Some(feed::Altitude::Ground) => Some(0), None => None },
                    "on_ground": c.alt == Some(feed::Altitude::Ground),
                    "ground_speed_kt": c.gs, "track_deg": c.track, "lat": c.pos.map(|p| p.lat), "lon": c.pos.map(|p| p.lon),
                    "range_nm": (r * 10.0).round() / 10.0, "bearing_deg": b.round(), "position_age_s": (t - c.pos_time).max(0.0).round(),
                    "role": milinfo::classify(c.icao_type.as_deref(), c.desc.as_deref(), c.category.as_deref()).role.code(),
                })
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let world = snap.contacts.iter().filter(|c| c.pos.is_some()).count();
    println!("{} military aircraft within {} NM of {} ({} worldwide)", rows.len(), scope::fmt_nm(cfg.range_nm), h.label, world);
    if rows.is_empty() {
        return Ok(());
    }
    println!("{:<9} {:<5} {:<4} {:>6} {:>4} {:>4} {:>6}  {:<7} {:<10} {}", "CALLSIGN", "TYPE", "ROLE", "ALT", "GS", "BRG", "RNG", "HEX", "REG", "DESCRIPTION");
    for (r, b, c) in rows {
        let role = milinfo::classify(c.icao_type.as_deref(), c.desc.as_deref(), c.category.as_deref()).role;
        let alt = app::alt_text(match c.alt { Some(feed::Altitude::Feet(a)) => Some(a), _ => None }, c.alt == Some(feed::Altitude::Ground));
        println!(
            "{:<9} {:<5} {:<4} {:>6} {:>4} {:>4} {:>6}  {:<7} {:<10} {}",
            c.callsign.clone().unwrap_or("-".into()),
            c.icao_type.clone().unwrap_or("-".into()),
            role.code(),
            alt,
            c.gs.map(|g| format!("{g:.0}")).unwrap_or("-".into()),
            format!("{b:03.0}"),
            format!("{r:.1}"),
            c.hex.to_uppercase(),
            c.reg.clone().unwrap_or("-".into()),
            c.desc.clone().unwrap_or_default()
        );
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
        _ => app::Overlay::None,
    };
    buf.reset();
    ui::draw_buf(&mut buf, area, &mut app);
    std::fs::write(out, buffer_to_ansi(&buf))?;
    eprintln!("{} tracks in scope, {} in the feed; wrote {}", app.visible.len(), app.tracks.map.len(), out.display());
    Ok(())
}
