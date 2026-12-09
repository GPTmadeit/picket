//! `picket bar`: the scope as a stream of JSON lines for a desktop panel (the Omarchy bar plugin
//! in `omarchy/`). It runs the same headless App as `picket watch`, keeps the sightings log, and
//! every couple of seconds prints one `state` line: what's in range (range and bearing from home,
//! never coordinates), the most notable worldwide, recent events and feed health. A `map` line
//! with the coastlines and borders around home, already projected onto the scope, comes first and
//! again whenever the range or home changes. It stops when whoever reads it goes away.

use crate::app::{App, Msg};
use crate::config::{Config, Home};
use crate::geo::{GeoBox, LatLon, Projection};
use crate::mapdata::{Kind, MapData};
use crate::{demo, feed, mapdata, now, scope, sightings};
use anyhow::{Context, Result};
use serde_json::{Value, json};
use std::io::Write;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// How many contacts in range a state line carries at most (nearest first).
const MAX_CONTACTS: usize = 80;

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// Coastlines, lakes, borders and states around `home` out to `range` NM, as polylines in scope
/// units (east, north) / range, so the bezel is the unit circle. Points closer than about one
/// pixel of a 300 px scope are dropped; segments well outside the bezel are cut.
pub fn map_lines(map: &MapData, home: LatLon, range: f64) -> Value {
    let proj = Projection::new(home);
    let nm_per_px = 2.0 * range / 300.0;
    let detailed = nm_per_px < 1.1;
    let z = scope::map_zoom(nm_per_px);
    let bbox = GeoBox::around(home, range * 1.1 + 1.0);
    let step = 1.0 / 150.0;
    let mut out = serde_json::Map::new();
    for (name, kind, extra) in [("coast", Kind::Coast, 3.0), ("lake", Kind::Lake, 1.0), ("border", Kind::Border, 3.0), ("state", Kind::State, 0.5)] {
        let layer = map.layer(kind, detailed);
        let zmax = ((z + extra) * 10.0).clamp(0.0, 255.0) as u8;
        let mut lines: Vec<Vec<f64>> = vec![];
        for c in &layer.chunks {
            if c.min_zoom > zmax || !bbox.intersects(c.min_lat as f64, c.max_lat as f64, c.min_lon as f64, c.max_lon as f64) {
                continue;
            }
            let mut cur: Vec<f64> = vec![];
            let mut last: Option<(f64, f64)> = None;
            for p in layer.points(c) {
                let Some((e, n)) = proj.forward(p[0] as f64, p[1] as f64) else {
                    last = None;
                    continue;
                };
                let (x, y) = (e / range, n / range);
                if x.hypot(y) > 1.15 {
                    if cur.len() >= 4 {
                        lines.push(std::mem::take(&mut cur));
                    }
                    cur.clear();
                    last = None;
                    continue;
                }
                if let Some((lx, ly)) = last
                    && (x - lx).hypot(y - ly) < step
                {
                    continue;
                }
                cur.push((x * 1000.0).round() / 1000.0);
                cur.push((y * 1000.0).round() / 1000.0);
                last = Some((x, y));
            }
            if cur.len() >= 4 {
                lines.push(cur);
            }
        }
        out.insert(name.into(), json!(lines));
    }
    let places: Vec<Value> = map
        .places
        .iter()
        .filter(|p| matches!(p.kind, mapdata::PlaceKind::City | mapdata::PlaceKind::Capital | mapdata::PlaceKind::Airbase))
        .filter_map(|p| {
            let (e, n) = proj.forward(p.lat, p.lon)?;
            let (x, y) = (e / range, n / range);
            (x.hypot(y) < 0.95).then(|| json!({"x": r1(x * 100.0) / 100.0, "y": r1(y * 100.0) / 100.0, "name": p.name, "kind": if p.kind == mapdata::PlaceKind::Airbase { "base" } else { "city" }, "rank": p.rank}))
        })
        .collect();
    let mut places = places;
    places.sort_by_key(|p| p["rank"].as_u64().unwrap_or(99));
    places.truncate(14);
    json!({"type": "map", "range_nm": range, "lines": out, "places": places})
}

fn contact(app: &App, hex: &str, range: f64, bearing: f64) -> Option<Value> {
    let t = app.tracks.get(hex)?;
    let c = &t.c;
    let role = t.info.role;
    let alt = t.alt_ft();
    let doing = app.doing.get(hex).and_then(|d| d.tag());
    Some(json!({
        "hex": c.hex,
        "ident": c.ident(),
        "domain": c.domain.code(),
        "role": role.code(),
        "role_name": role.name(),
        "symbol": role.symbol().to_string(),
        "type": c.icao_type,
        "name": t.info.name.map(str::to_string).or_else(|| c.desc.clone()),
        "operator": c.operator,
        "country": t.country,
        "range_nm": r1(range),
        "bearing": bearing.round(),
        "alt_ft": alt,
        "alt": if t.is_sea() { Value::Null } else { json!(crate::app::alt_text(alt, t.on_ground())) },
        "gs_kt": c.gs.map(f64::round),
        "track": c.track.map(f64::round),
        "sea": t.is_sea(),
        "notable": t.notable,
        "emergency": c.emergency,
        "squawk": c.squawk,
        "watched": t.watched,
        "doing": doing,
        "age_s": t.pos_age(app.now).round(),
        "score": crate::rank::track_score(t, range, app.cfg.log_radius_nm),
    }))
}

fn state(app: &App, label: &str, t: f64) -> Value {
    let contacts: Vec<Value> = app.visible.iter().filter(|v| v.range <= app.range).take(MAX_CONTACTS).filter_map(|v| contact(app, &v.hex, v.range, v.bearing)).collect();
    let in_range = app.visible.iter().filter(|v| v.range <= app.range).count();
    let beyond: Vec<Value> = app.beyond.iter().filter_map(|v| contact(app, &v.hex, v.range, v.bearing)).collect();
    let top: Vec<Value> = app.top.iter().take(5).filter_map(|v| contact(app, &v.hex, v.range, v.bearing)).collect();
    // The aisstream connection coming and going (and, while the bar steps aside for the scope,
    // the "add a key" hint) is noise in a dropdown.
    let noise = |t: &str| t.contains("AISSTREAM") || t.contains("AIS KEY");
    let events: Vec<Value> = app.log.iter().rev().filter(|l| !noise(&l.text)).take(8).map(|l| json!({"t": l.t.round(), "kind": l.kind.tag().trim(), "text": l.text})).collect();
    let feeds: Vec<Value> = app.statuses.iter().filter(|s| !s.idle).map(|s| json!({"name": s.id.name(), "ok": s.ok, "count": s.count, "error": s.error})).collect();
    let air = contacts.iter().filter(|c| c["domain"] != "SEA").count();
    json!({
        "type": "state",
        "t": t.round(),
        "version": env!("CARGO_PKG_VERSION"),
        "home": label,
        "range_nm": app.range,
        "alert_nm": app.cfg.alert_radius_nm,
        "ready": app.last_snapshot.is_some(),
        "demo": app.demo,
        "in_range": in_range,
        "air": air,
        "sea": contacts.len() - air,
        "emergency": contacts.iter().any(|c| !c["emergency"].is_null()),
        "close": contacts.iter().filter(|c| c["range_nm"].as_f64().unwrap_or(1e9) <= app.cfg.alert_radius_nm).count(),
        "world_air": app.global_count,
        "world_sea": app.global_sea,
        "contacts": contacts,
        "beyond": beyond,
        "top": top,
        "events": events,
        "feeds": feeds,
    })
}

/// The Omarchy bar plugin, carried in the binary so `--install` and `picket update` can lay it down.
pub const PLUGIN_ID: &str = "gptmadeit.picket";
const PLUGIN_FILES: [(&str, &str); 5] = [
    ("manifest.json", include_str!("../omarchy/gptmadeit.picket/manifest.json")),
    ("BarWidget.qml", include_str!("../omarchy/gptmadeit.picket/BarWidget.qml")),
    ("Panel.qml", include_str!("../omarchy/gptmadeit.picket/Panel.qml")),
    ("Radar.qml", include_str!("../omarchy/gptmadeit.picket/Radar.qml")),
    ("i18n/en.json", include_str!("../omarchy/gptmadeit.picket/i18n/en.json")),
];

fn plugin_dir() -> Option<std::path::PathBuf> {
    Some(dirs::config_dir()?.join("omarchy/plugins").join(PLUGIN_ID))
}

fn write_plugin(dir: &std::path::Path) -> Result<()> {
    for (name, text) in PLUGIN_FILES {
        let p = dir.join(name);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
        }
        // Only touch what changed: the shell reloads the plugin on every write.
        if std::fs::read_to_string(&p).ok().as_deref() != Some(text) {
            std::fs::write(&p, text).with_context(|| format!("writing {}", p.display()))?;
        }
    }
    Ok(())
}

fn omarchy(args: &[&str]) -> Result<()> {
    let st = std::process::Command::new("omarchy").args(args).status().context("running omarchy (is this Omarchy?)")?;
    if !st.success() {
        anyhow::bail!("omarchy {} failed", args.join(" "));
    }
    Ok(())
}

/// `picket bar --install`: puts the plugin in place and the widget on the bar, next to the clock.
pub fn install() -> Result<()> {
    let dir = plugin_dir().context("no config directory")?;
    if !std::path::Path::new("/usr/share/omarchy").exists() && which("omarchy").is_none() {
        anyhow::bail!("this looks like it isn't Omarchy: the bar plugin is for the Omarchy shell");
    }
    write_plugin(&dir)?;
    // A brand-new plugin folder has to be found before the bar will take it.
    let _ = std::process::Command::new("omarchy-shell").args(["shell", "rescanPlugins"]).status();
    let mut placed = false;
    for _ in 0..10 {
        let put = std::process::Command::new("omarchy").args(["bar", "put", PLUGIN_ID, "--section", "centerEnd", "--index", "0"]).output();
        if put.as_ref().is_ok_and(|o| o.status.success()) {
            placed = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    if !placed {
        omarchy(&["bar", "put", PLUGIN_ID, "--section", "centerEnd", "--index", "0"])?;
    }
    println!("picket is on the bar (plugin in {}).", dir.display());
    println!("Click the radar for the dropdown; right or middle click opens the full scope.");
    println!("Move it with `omarchy bar move {PLUGIN_ID} --section right`, remove it with `picket bar --uninstall`.");
    Ok(())
}

pub fn uninstall() -> Result<()> {
    let _ = std::process::Command::new("omarchy").args(["plugin", "disable", PLUGIN_ID]).status();
    if let Some(dir) = plugin_dir()
        && dir.exists()
    {
        std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        let _ = std::process::Command::new("omarchy-shell").args(["shell", "rescanPlugins"]).status();
        println!("removed {}", dir.display());
    } else {
        println!("the bar plugin isn't installed");
    }
    Ok(())
}

/// After `picket update`: refresh the plugin files, if the plugin is installed.
pub fn refresh_plugin_if_installed() {
    if let Some(dir) = plugin_dir()
        && dir.join("manifest.json").exists()
    {
        match write_plugin(&dir) {
            Ok(()) => println!("refreshed the bar plugin"),
            Err(e) => eprintln!("couldn't refresh the bar plugin: {e:#}"),
        }
    }
}

fn which(cmd: &str) -> Option<std::path::PathBuf> {
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join(cmd)).find(|f| f.is_file()))
}

/// Subcommands that never hold an aisstream connection for long.
const SHORT_LIVED: [&str; 12] = ["bar", "demo", "render", "list", "log", "stats", "export", "sources", "update", "watchlist", "ais-key", "help"];

/// Whether another picket that keeps an aisstream connection open (the scope, or `picket watch`)
/// is running. aisstream takes one connection per key, so the bar steps aside for it.
fn scope_running(own: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(dir) = std::fs::read_dir("/proc") else { return false };
        for e in dir.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            if pid == own {
                continue;
            }
            let Ok(raw) = std::fs::read(e.path().join("cmdline")) else { continue };
            let mut args = raw.split(|b| *b == 0).filter(|a| !a.is_empty()).map(|a| String::from_utf8_lossy(a).into_owned());
            let Some(argv0) = args.next() else { continue };
            if std::path::Path::new(&argv0).file_name().and_then(|n| n.to_str()) != Some("picket") {
                continue;
            }
            if !args.any(|a| SHORT_LIVED.contains(&a.as_str())) {
                return true;
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = own;
        false
    }
}

/// Whether this program file was replaced on disk since it started (Linux shows the old one as
/// deleted).
fn replaced() -> bool {
    std::fs::read_link("/proc/self/exe").is_ok_and(|p| p.to_string_lossy().ends_with(" (deleted)"))
}

/// Prints one line; false when the reader has gone.
fn emit(out: &mut impl Write, v: &Value) -> bool {
    writeln!(out, "{v}").and_then(|_| out.flush()).is_ok()
}

pub fn run(mut cfg: Config, demo: bool, every: f64) -> Result<()> {
    if cfg.home.is_none() {
        if demo {
            cfg.home = Some(Home { lat: 38.8, lon: -104.7, label: "Colorado Springs, CO".into() });
        } else {
            let mut out = std::io::stdout().lock();
            emit(&mut out, &json!({"type": "error", "error": "no location yet: open picket once (or run `picket --at \"your town\" list`) to set it"}));
            return Ok(());
        }
    }
    let map = mapdata::load()?;
    let (tx, rx) = mpsc::channel::<Msg>();
    let stop = Arc::new(AtomicBool::new(false));
    let quit = Arc::new(AtomicBool::new(false));
    {
        let quit = quit.clone();
        ctrlc::set_handler(move || quit.store(true, Ordering::Relaxed)).context("setting up the stop signal")?;
    }
    let mut link = None;
    if !demo {
        sightings::compact(now());
        sightings::compact_trails(now());
        feed::spawn(crate::feeds_of(&cfg), Duration::from_secs_f64(cfg.poll_seconds), stop.clone(), tx.clone(), Msg::Snapshot);
        let (l, _errors) = crate::start_sources(&cfg, &stop, &tx, Msg::Snapshot);
        link = l;
    }
    let mut app = App::new(cfg, map, demo, now(), Some(tx));
    app.headless = true;
    app.overlay = crate::app::Overlay::None;
    app.ships = link;
    app.push_ship_settings();
    let label = if app.cfg.mask_position { "your AO".to_string() } else { app.home_label.clone() };
    let mut out = std::io::stdout().lock();
    let mut map_key: Option<(u64, u64, u64)> = None;
    let mut next_state = 0.0;
    let mut next_demo = 0.0;
    let every = every.clamp(0.5, 60.0);
    let own = std::process::id();
    let mut yielded = false;
    let mut next_check = 0.0;
    while !quit.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(m) => {
                app.on_msg(m);
                while let Ok(m) = rx.try_recv() {
                    app.on_msg(m);
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let t = now();
        if app.demo && t >= next_demo {
            next_demo = t + 2.0;
            app.on_msg(Msg::Snapshot(demo::snapshot(app.home, t)));
        }
        if t >= next_check {
            next_check = t + 5.0;
            // `picket update` swapped the binary: stop, and the bar starts the new one.
            if replaced() {
                break;
            }
            if app.ships.is_some() {
                let other = scope_running(own);
                if other != yielded {
                    yielded = other;
                    if other {
                        if let Some(sh) = &app.ships
                            && let Ok(mut w) = sh.lock()
                        {
                            w.key = None;
                        }
                    } else {
                        app.push_ship_settings();
                    }
                }
            }
        }
        app.update(0.25, t);
        app.outbox.clear();
        let key = (app.home.lat.to_bits(), app.home.lon.to_bits(), app.range.to_bits());
        if map_key != Some(key) {
            map_key = Some(key);
            if !emit(&mut out, &map_lines(&app.map, app.home, app.range)) {
                break;
            }
        }
        if t >= next_state {
            next_state = t + every;
            let mut v = state(&app, &label, t);
            v["ships_yielded"] = json!(yielded);
            if !emit(&mut out, &v) {
                break;
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    app.finish();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plugin_files_are_whole() {
        let manifest: Value = serde_json::from_str(PLUGIN_FILES[0].1).unwrap();
        assert_eq!(manifest["id"], PLUGIN_ID);
        let en: Value = serde_json::from_str(PLUGIN_FILES[4].1).unwrap();
        // Every string the panel asks for is in the catalog.
        let panel = PLUGIN_FILES[2].1;
        for part in panel.split("strings.t(\"").skip(1) {
            let key = part.split('"').next().unwrap();
            assert!(en.get(key).is_some(), "missing {key}");
        }
        // Feed text is never read as markup.
        for (name, text) in PLUGIN_FILES {
            if name.ends_with(".qml") {
                assert!(!text.contains("Text.RichText") && !text.contains("Text.StyledText"), "{name}");
            }
        }
    }

    #[test]
    fn map_lines_stay_inside_the_scope() {
        let map = mapdata::load().unwrap();
        // Norfolk, VA: coast, state lines and a border-free view.
        let v = map_lines(&map, LatLon::new(36.85, -76.29), 150.0);
        let coast = v["lines"]["coast"].as_array().unwrap();
        assert!(!coast.is_empty());
        for l in coast {
            let l = l.as_array().unwrap();
            assert!(l.len() >= 4 && l.len() % 2 == 0);
            for p in l.chunks(2) {
                assert!(p[0].as_f64().unwrap().hypot(p[1].as_f64().unwrap()) <= 1.16);
            }
        }
        assert!(!v["lines"]["state"].as_array().unwrap().is_empty());
    }

    #[test]
    fn demo_state_has_contacts_without_coordinates() {
        let mut cfg = Config::default();
        cfg.home = Some(Home { lat: 38.8, lon: -104.7, label: "Colorado Springs, CO".into() });
        let map = mapdata::load().unwrap();
        let t = now();
        let mut app = App::new(cfg, map, true, t, None);
        app.recorder.write = false;
        app.recorder.read = false;
        app.headless = true;
        app.on_msg(Msg::Snapshot(demo::snapshot(app.home, t)));
        app.update(0.25, t);
        let s = state(&app, "Colorado Springs, CO", t);
        assert!(s["in_range"].as_u64().unwrap() > 0);
        let text = s.to_string();
        assert!(!text.contains("\"lat\"") && !text.contains("\"lon\""));
        assert!(s["contacts"][0]["symbol"].as_str().is_some());
    }
}
