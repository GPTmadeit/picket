//! `picket watch`: the scope without the screen. It follows the same feeds, keeps the sightings
//! log, and prints (and, on a desktop, pops up) the alerts the scope would show: traffic inside
//! your alert radius, emergency squawks, and rare or strategic aircraft. `picket log` reads what
//! it wrote. On Linux it can install itself as a systemd user service.

use crate::app::{App, EvKind, Msg};
use crate::config::Config;
use crate::{feed, mapdata, now, scope, ships, sightings};
use anyhow::{Context, Result, bail};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

pub const UNIT: &str = "picket-watch.service";

fn stamp(t: f64) -> String {
    chrono::DateTime::from_timestamp(t as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()
}

/// A desktop notification, where there's a way to send one. Failing quietly is fine: the line
/// is printed either way.
fn notify(kind: EvKind, body: &str) {
    let title = match kind {
        EvKind::Emergency => "picket: EMERGENCY",
        EvKind::Close => "picket: traffic near you",
        EvKind::Notable => "picket: notable aircraft",
        EvKind::Activity => "picket: activity",
        _ => "picket: new contact",
    };
    #[cfg(target_os = "linux")]
    {
        let urgency = if kind == EvKind::Emergency { "critical" } else { "normal" };
        let _ = std::process::Command::new("notify-send").args(["-a", "picket", "-u", urgency, title, body]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    }
    #[cfg(target_os = "macos")]
    {
        let esc = |s: &str| s.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("display notification \"{}\" with title \"{}\"", esc(body), esc(title));
        let _ = std::process::Command::new("osascript").args(["-e", &script]).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (title, body);
    }
}

pub fn run(cfg: Config, all: bool) -> Result<()> {
    let Some(h) = cfg.home.clone() else {
        bail!("no location yet: run `picket --at \"your town\" watch`, or start picket once and set it");
    };
    sightings::compact(now());
    sightings::compact_trails(now());
    let notify_on = cfg.notify;
    let map = mapdata::load()?;
    let (tx, rx) = mpsc::channel::<Msg>();
    let stop = Arc::new(AtomicBool::new(false));
    let quit = Arc::new(AtomicBool::new(false));
    {
        let quit = quit.clone();
        ctrlc::set_handler(move || quit.store(true, Ordering::Relaxed)).context("setting up the stop signal")?;
    }
    feed::spawn(crate::feeds_of(&cfg), Duration::from_secs_f64(cfg.poll_seconds), stop.clone(), tx.clone(), Msg::Snapshot);
    let sea = crate::ship_feeds_of(&cfg);
    let mut link = None;
    if !sea.is_empty() {
        let shared: ships::Shared = Default::default();
        if let Ok(mut w) = shared.lock() {
            *w = ships::Wanted { key: cfg.ais_key(), view: None, world: cfg.ais_area == "world" };
        }
        ships::spawn(shared.clone(), sea, stop.clone(), tx.clone(), Msg::Snapshot);
        link = Some(shared);
    }
    let alert_r = cfg.alert_radius_nm;
    let log_r = cfg.log_radius_nm;
    let range = cfg.range_nm;
    let mut app = App::new(cfg, map, false, now(), Some(tx));
    app.headless = true;
    app.overlay = crate::app::Overlay::None;
    app.ships = link;
    app.push_ship_settings();
    let label = if app.cfg.mask_position { "your AO".to_string() } else { h.label.clone() };
    println!(
        "{} picket {} watching {} NM around {label}: alerts inside {} NM, logging inside {} NM{}",
        stamp(now()),
        env!("CARGO_PKG_VERSION"),
        scope::fmt_nm(range),
        scope::fmt_nm(alert_r),
        scope::fmt_nm(log_r),
        if notify_on { ", desktop notifications on" } else { "" }
    );
    let mut said_up = false;
    while !quit.load(Ordering::Relaxed) {
        match rx.recv_timeout(Duration::from_secs(1)) {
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
        app.update(1.0, t);
        if !said_up && app.last_snapshot.is_some() {
            said_up = true;
            println!("{} feeds up: {} in range, {} military aircraft worldwide", stamp(t), app.visible.len(), app.global_count);
        }
        for (kind, text) in std::mem::take(&mut app.outbox) {
            let alert = matches!(kind, EvKind::Close | EvKind::Emergency | EvKind::Notable);
            let wanted = alert || kind == EvKind::Activity || (all && kind == EvKind::New);
            if !wanted {
                continue;
            }
            println!("{} {} {text}", stamp(t), kind.tag());
            if notify_on && (alert || all) {
                notify(kind, &text);
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    app.finish();
    println!("{} stopped; sightings saved", stamp(now()));
    Ok(())
}

/// `picket log`: what came by.
pub fn log(cfg: &Config, hours: f64, top: bool, json: bool) -> Result<()> {
    let since = now() - hours * 3600.0;
    let mut v = sightings::recent(since);
    let radius = cfg.log_radius_nm;
    if top {
        v.sort_by(|a, b| crate::rank::sighting_score(b, radius).cmp(&crate::rank::sighting_score(a, radius)).then(b.last.total_cmp(&a.last)));
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&v)?);
        return Ok(());
    }
    let span = if hours >= 48.0 { format!("{:.0} days", hours / 24.0) } else { format!("{hours:.0} h") };
    println!("{} sightings within {} NM in the last {span}{}", v.len(), scope::fmt_nm(radius), if top { ", most notable first" } else { "" });
    if v.is_empty() {
        let where_ = sightings::path().map(|p| p.display().to_string()).unwrap_or_default();
        println!("the log fills while the scope or `picket watch` is running ({where_})");
        return Ok(());
    }
    use std::fmt::Write as _;
    let mut out = String::new();
    let _ = writeln!(out, "{:<17} {:<12} {:<5} {:<4} {:>4} {:>7} {:>4} {:>6} {:<3}  NOTE", "WHEN", "CALLSIGN/NAME", "TYPE", "ROLE", "SCR", "CLOSEST", "BRG", "ALT", "CC");
    for s in &v {
        let first = chrono::DateTime::from_timestamp(s.first as i64, 0).map(|d| d.with_timezone(&chrono::Local));
        let last = chrono::DateTime::from_timestamp(s.last as i64, 0).map(|d| d.with_timezone(&chrono::Local));
        let when = match (first, last) {
            (Some(a), Some(b)) => format!("{}-{}", a.format("%m-%d %H:%M"), b.format("%H:%M")),
            _ => "-".into(),
        };
        let note = match (&s.notable, &s.emergency) {
            (_, Some(e)) => e.clone(),
            (Some(n), None) => n.clone(),
            _ => s.desc.clone().unwrap_or_default(),
        };
        let alt = match s.min_alt {
            Some(a) if !s.is_sea() => crate::app::alt_text(Some(a), a == 0),
            _ => "-".into(),
        };
        let _ = writeln!(
            out,
            "{:<17} {:<12} {:<5} {:<4} {:>4} {:>7} {:>4} {:>6} {:<3}  {}",
            when,
            s.ident.chars().take(12).collect::<String>(),
            s.typ.clone().unwrap_or_else(|| if s.is_sea() { "SHIP".into() } else { "-".into() }),
            s.role,
            crate::rank::sighting_score(s, radius),
            format!("{:.1}", s.min_nm),
            format!("{:03.0}", s.min_brg),
            alt,
            s.country.clone().unwrap_or_default(),
            note
        );
    }
    // Quietly stop if the reader goes away (`picket log | head`).
    use std::io::Write as _;
    let _ = std::io::stdout().write_all(out.as_bytes());
    Ok(())
}

#[cfg(target_os = "linux")]
fn unit_path() -> Result<std::path::PathBuf> {
    Ok(dirs::config_dir().context("no config directory")?.join("systemd/user").join(UNIT))
}

#[cfg(target_os = "linux")]
fn systemctl(args: &[&str]) -> Result<()> {
    let st = std::process::Command::new("systemctl").arg("--user").args(args).status().context("running systemctl")?;
    if !st.success() {
        bail!("systemctl --user {} failed", args.join(" "));
    }
    Ok(())
}

/// Restarts the background watcher after an update, if there is one.
pub fn restart_service_if_installed() {
    #[cfg(target_os = "linux")]
    if unit_path().is_ok_and(|p| p.exists()) {
        let _ = std::process::Command::new("systemctl").args(["--user", "try-restart", UNIT]).status();
    }
}

#[cfg(target_os = "linux")]
pub fn install(cfg: &Config) -> Result<()> {
    if cfg.home.is_none() {
        bail!("set your location first: picket --at \"your town\" watch --install");
    }
    let exe = std::env::current_exe().context("finding this program")?;
    let p = unit_path()?;
    std::fs::create_dir_all(p.parent().expect("has a parent"))?;
    let mut env = String::new();
    if let Some(d) = std::env::var_os("PICKET_CONFIG_DIR") {
        env.push_str(&format!("Environment=PICKET_CONFIG_DIR={}\n", d.to_string_lossy()));
    }
    let unit = format!(
        "[Unit]\nDescription=picket: log and announce military traffic near you\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nExecStart={} watch\n{env}Restart=on-failure\nRestartSec=30\nNice=10\n\n[Install]\nWantedBy=default.target\n",
        exe.display()
    );
    std::fs::write(&p, unit)?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "--now", UNIT])?;
    println!("installed {} and started it", p.display());
    println!("it starts when you log in. Follow it with: journalctl --user -u picket-watch -f");
    println!("see what it logged with: picket log · remove it with: picket watch --uninstall");
    Ok(())
}

#[cfg(target_os = "linux")]
pub fn uninstall() -> Result<()> {
    let p = unit_path()?;
    if !p.exists() {
        println!("no background watcher is installed");
        return Ok(());
    }
    let _ = systemctl(&["disable", "--now", UNIT]);
    std::fs::remove_file(&p)?;
    let _ = systemctl(&["daemon-reload"]);
    println!("stopped and removed the background watcher (the sightings log is kept)");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn install(_: &Config) -> Result<()> {
    bail!("--install sets up a systemd user service, which is Linux only; run `picket watch` from your own start-up items instead")
}

#[cfg(not(target_os = "linux"))]
pub fn uninstall() -> Result<()> {
    bail!("--uninstall is Linux only")
}
