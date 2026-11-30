//! Everything around the scope: header, contact list, track card, event log, footer, overlays.

use crate::app::{App, EvKind, InputKind, Overlay, REGIONS, alt_text};
use crate::feed::FeedId;
use crate::geo;
use crate::milinfo::Role;
use crate::scope;
use crate::theme::{Palette, Rgb};
use crate::tracks;
use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

pub const MIN_W: u16 = 60;
pub const MIN_H: u16 = 18;

pub const LOGO: [&str; 6] = [
    "██████╗ ██╗ ██████╗██╗  ██╗███████╗████████╗",
    "██╔══██╗██║██╔════╝██║ ██╔╝██╔════╝╚══██╔══╝",
    "██████╔╝██║██║     █████╔╝ █████╗     ██║   ",
    "██╔═══╝ ██║██║     ██╔═██╗ ██╔══╝     ██║   ",
    "██║     ██║╚██████╗██║  ██╗███████╗   ██║   ",
    "╚═╝     ╚═╝ ╚═════╝╚═╝  ╚═╝╚══════╝   ╚═╝   ",
];

/// Writes clipped text, leaving the background alone. Returns the column after it.
fn text(buf: &mut Buffer, x: u16, y: u16, max_x: u16, s: &str, fg: Rgb, bold: bool) -> u16 {
    let mut cx = x;
    for ch in s.chars() {
        if cx >= max_x {
            break;
        }
        if let Some(c) = buf.cell_mut((cx, y)) {
            c.set_char(ch).set_fg(fg.color());
            if bold {
                c.modifier.insert(Modifier::BOLD);
            }
        }
        cx += 1;
    }
    cx
}

fn text_bg(buf: &mut Buffer, x: u16, y: u16, max_x: u16, s: &str, fg: Rgb, bg: Rgb, bold: bool) -> u16 {
    let end = text(buf, x, y, max_x, s, fg, bold);
    for cx in x..end {
        if let Some(c) = buf.cell_mut((cx, y)) {
            c.set_bg(bg.color());
        }
    }
    end
}

fn right(buf: &mut Buffer, right_edge: u16, y: u16, s: &str, fg: Rgb, bold: bool) -> u16 {
    let x = right_edge.saturating_sub(s.chars().count() as u16);
    text(buf, x, y, right_edge, s, fg, bold);
    x
}

fn fill(buf: &mut Buffer, r: Rect, bg: Color) {
    let r = buf.area().intersection(r);
    for y in r.top()..r.bottom() {
        for x in r.left()..r.right() {
            if let Some(c) = buf.cell_mut((x, y)) {
                c.set_char(' ').set_bg(bg).set_fg(Color::Reset);
                c.modifier = Modifier::empty();
            }
        }
    }
}

/// A double-line box. A solid background is used for pop-ups so the scope doesn't show through.
fn frame_box(buf: &mut Buffer, r: Rect, pal: &Palette, title: &str, solid: bool) {
    if r.width < 4 || r.height < 2 {
        return;
    }
    if solid {
        fill(buf, r, pal.bg.color());
    }
    let c = pal.panel;
    let (rx, by) = (r.right() - 1, r.bottom() - 1);
    for x in r.x + 1..rx {
        text(buf, x, r.y, x + 1, "═", c, false);
        text(buf, x, by, x + 1, "═", c, false);
    }
    for y in r.y + 1..by {
        text(buf, r.x, y, r.x + 1, "║", c, false);
        text(buf, rx, y, rx + 1, "║", c, false);
    }
    text(buf, r.x, r.y, r.x + 1, "╔", c, false);
    text(buf, rx, r.y, rx + 1, "╗", c, false);
    text(buf, r.x, by, r.x + 1, "╚", c, false);
    text(buf, rx, by, rx + 1, "╝", c, false);
    if !title.is_empty() {
        let x = text(buf, r.x + 2, r.y, rx, " ", c, false);
        let x = text(buf, x, r.y, rx, title, pal.text_hi, true);
        text(buf, x, r.y, rx, " ", c, false);
    }
}

fn divider(buf: &mut Buffer, r: Rect, y: u16, pal: &Palette, title: &str, right_note: &str) {
    let rx = r.right() - 1;
    text(buf, r.x, y, r.x + 1, "╠", pal.panel, false);
    for x in r.x + 1..rx {
        text(buf, x, y, x + 1, "═", pal.panel, false);
    }
    text(buf, rx, y, rx + 1, "╣", pal.panel, false);
    if !title.is_empty() {
        let x = text(buf, r.x + 2, y, rx, " ", pal.panel, false);
        let x = text(buf, x, y, rx, title, pal.text_hi, true);
        text(buf, x, y, rx, " ", pal.panel, false);
    }
    if !right_note.is_empty() {
        let w = right_note.chars().count() as u16 + 2;
        let x = rx.saturating_sub(w + 1);
        let x = text(buf, x, y, rx, " ", pal.panel, false);
        let x = text(buf, x, y, rx, right_note, pal.text_dim, false);
        text(buf, x, y, rx, " ", pal.panel, false);
    }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let buf = f.buffer_mut();
    draw_buf(buf, area, app);
}

pub fn draw_buf(buf: &mut Buffer, area: Rect, app: &mut App) {
    let pal = app.palette.clone();
    if area.width < MIN_W || area.height < MIN_H {
        let msg = format!("PICKET NEEDS {MIN_W}x{MIN_H} OR MORE (THIS IS {}x{})", area.width, area.height);
        let y = area.y + area.height / 2;
        let x = area.x + area.width.saturating_sub(msg.chars().count() as u16) / 2;
        text(buf, x, y, area.right(), &msg, pal.text, true);
        return;
    }
    let panel_w = if app.panel && area.width >= 100 { (area.width / 4).clamp(40, 50) } else { 0 };
    let scope_r = Rect::new(area.x, area.y + 1, area.width - panel_w, area.height - 2);
    let panel_r = Rect::new(area.right() - panel_w, area.y + 1, panel_w, area.height - 2);
    app.scope_rect = scope_r;
    let mut cache = std::mem::take(&mut app.scope);
    scope::draw(buf, scope_r, app, &mut cache, app.now);
    if let Some(g) = cache.geom {
        app.reach = g.reach_nm();
    }
    app.scope = cache;
    app.list_hits.clear();
    if panel_w > 0 {
        panel(buf, panel_r, app, &pal);
    }
    header(buf, Rect::new(area.x, area.y, area.width, 1), app, &pal);
    footer(buf, Rect::new(area.x, area.bottom() - 1, area.width, 1), app, &pal);
    overlay(buf, area, app, &pal);
}

fn header(buf: &mut Buffer, r: Rect, app: &App, pal: &Palette) {
    let y = r.y;
    let max = r.right();
    let utc = chrono::DateTime::from_timestamp(app.now as i64, 0).unwrap_or_else(chrono::Utc::now);
    let local = utc.with_timezone(&chrono::Local);
    let clock = if r.width >= 120 {
        format!(" {}  {}Z  LCL {} ", utc.format("%d %b %Y").to_string().to_uppercase(), utc.format("%H:%M:%S"), local.format("%H:%M"))
    } else {
        format!(" {}Z ", utc.format("%H:%M:%S"))
    };
    let mut right_x = max.saturating_sub(clock.chars().count() as u16);
    text(buf, right_x, y, max, &clock, pal.text_hi, false);
    if app.demo {
        right_x = right_x.saturating_sub(7);
        text_bg(buf, right_x, y, right_x + 6, " DEMO ", pal.bg, pal.warn, true);
    }
    if app.replay.is_some() {
        right_x = right_x.saturating_sub(9);
        text_bg(buf, right_x, y, right_x + 8, " REPLAY ", pal.bg, pal.info, true);
    }
    // Left side, shortened to whatever room the clock leaves.
    let lmax = right_x.saturating_sub(1);
    let ao = if app.cfg.mask_position { "MASKED".to_string() } else { app.home_label.to_uppercase() };
    let full = 4 + 6 + 31 + 5 + ao.chars().count() as u16 + 1;
    let mut x = text(buf, r.x, y, lmax, " ◢◤ ", pal.accent, true);
    x = text(buf, x, y, lmax, "PICKET", pal.text_hi, true);
    if r.x + full <= lmax {
        x = text(buf, x, y, lmax, " // MIL AIR & SEA SURVEILLANCE ", pal.text_dim, false);
    } else {
        x = text(buf, x, y, lmax, " ", pal.text_dim, false);
    }
    x = text(buf, x, y, lmax, "═ AO ", pal.panel, false);
    x = text(buf, x, y, lmax, &ao, pal.text, true);
    x = text(buf, x, y, lmax, " ", pal.panel, false);
    for cx in x..right_x {
        text(buf, cx, y, cx + 1, "═", pal.panel, false);
    }
}

/// The replay's footer: keys, a timeline with how busy each part of it was, and the clock.
fn replay_bar(buf: &mut Buffer, r: Rect, pal: &Palette, rp: &crate::replay::Replay) {
    let (y, max) = (r.y, r.right());
    let keys: &[(&str, &str)] = &[("space", if rp.playing { "pause" } else { "play" }), ("←→", "±10m"), ("< >", "speed"), ("r", "live")];
    let mut x = r.x + 1;
    for (k, what) in keys {
        x = text(buf, x, y, max, k, pal.accent, true);
        x = text(buf, x, y, max, &format!(" {what}  "), pal.text_dim, false);
    }
    let when = |t: f64| chrono::DateTime::from_timestamp(t as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%a %H:%M").to_string()).unwrap_or_default();
    let clock = format!(" {} {} {:.0}× ", if rp.playing { "▶" } else { "■" }, when(rp.t), rp.speed);
    let start_label = format!("{} ", when(rp.start));
    let cw = clock.chars().count() as u16;
    let bar_x = x + start_label.chars().count() as u16;
    let bar_end = max.saturating_sub(cw + 6);
    if bar_end <= bar_x + 10 {
        text(buf, max.saturating_sub(cw), y, max, &clock, pal.text_hi, true);
        return;
    }
    text(buf, x, y, max, &start_label, pal.text_dim, false);
    let n = (bar_end - bar_x) as usize;
    let dens = rp.density(n);
    let peak = dens.iter().copied().max().unwrap_or(0).max(1);
    let k = ((rp.t - rp.start) / (rp.end - rp.start).max(1.0)).clamp(0.0, 1.0);
    let head = ((n - 1) as f64 * k).round() as usize;
    const LEVELS: [char; 5] = ['─', '▁', '▂', '▄', '▆'];
    for (i, d) in dens.iter().enumerate() {
        let lvl = if *d == 0 { 0 } else { 1 + (d * 3).div_ceil(peak).min(3) };
        let (ch, c) = if i == head { ('●', pal.text_hi) } else if i < head { (LEVELS[lvl], pal.accent) } else { (LEVELS[lvl], pal.text_dim) };
        text(buf, bar_x + i as u16, y, max, &ch.to_string(), c, i == head);
    }
    text(buf, bar_end + 1, y, max, "now", pal.text_dim, false);
    text(buf, max.saturating_sub(cw), y, max, &clock, pal.text_hi, true);
}

fn footer(buf: &mut Buffer, r: Rect, app: &App, pal: &Palette) {
    let y = r.y;
    let max = r.right();
    if let Some(rp) = &app.replay {
        replay_bar(buf, r, pal, rp);
        return;
    }
    let keys: &[(&str, &str)] = &[
        ("+/-", "zoom"),
        ("←↑↓→", "pan"),
        ("tab", "select"),
        ("f", "follow"),
        ("g", "goto"),
        ("/", "filter"),
        ("m", "map"),
        ("t", "theme"),
        ("s", "sweep"),
        ("?", "help"),
        ("q", "quit"),
    ];
    // Feed state on the right.
    let mut status: Vec<(String, Rgb)> = vec![];
    if let Some(v) = &app.update_available {
        status.push((format!(" UPDATE {v}: picket update "), pal.warn));
    }
    if app.demo {
        status.push(("SIMULATED ".into(), pal.warn));
    } else if app.statuses.is_empty() {
        status.push(("CONNECTING… ".into(), pal.text_dim));
    } else {
        for s in app.statuses.iter().filter(|s| !s.idle) {
            status.push((format!("{} ", s.id.short()), pal.text_dim));
            if s.id == FeedId::AisStream && s.error.as_deref() == Some(crate::ships::NO_KEY) {
                status.push(("KEY? a ".into(), pal.warn));
                continue;
            }
            if s.error.as_deref() == Some(crate::ships::CONNECTING) {
                status.push(("◌ ".into(), pal.text_dim));
                continue;
            }
            let limited = s.error.as_deref().is_some_and(|e| e.starts_with("RATE LIMITED"));
            let (dot, c) = if s.ok {
                ("●", pal.accent)
            } else if limited {
                ("◔", pal.warn)
            } else {
                ("○", pal.alert)
            };
            status.push((format!("{dot} "), c));
        }
        if let Some(t) = app.last_snapshot {
            let age = (app.now - t).max(0.0);
            let c = if age > 30.0 { pal.alert } else { pal.text_dim };
            status.push((format!("{:.0}s ", age), c));
        }
    }
    let status_w: u16 = status.iter().map(|(s, _)| s.chars().count() as u16).sum();
    let keys_end = max.saturating_sub(status_w + 1);
    let mut x = r.x + 1;
    for (k, what) in keys {
        let need = (k.chars().count() + what.chars().count() + 3) as u16;
        if x + need > keys_end {
            break;
        }
        x = text(buf, x, y, keys_end, k, pal.accent, true);
        x = text(buf, x, y, keys_end, &format!(" {what}  "), pal.text_dim, false);
    }
    let mut sx = max.saturating_sub(status_w);
    for (s, c) in status {
        sx = text(buf, sx, y, max, &s, c, false);
    }
}

fn sparkline(vals: &[i32], width: usize) -> String {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    if vals.is_empty() || width == 0 {
        return String::new();
    }
    let take = &vals[vals.len().saturating_sub(width)..];
    let (lo, hi) = (*take.iter().min().unwrap_or(&0), *take.iter().max().unwrap_or(&0));
    let span = (hi - lo).max(500) as f64;
    take.iter().map(|v| BARS[(((v - lo) as f64 / span) * 7.0).round().clamp(0.0, 7.0) as usize]).collect()
}

fn fmt_secs(s: f64) -> String {
    let s = s.max(0.0) as u64;
    if s >= 3600 { format!("{}h{:02}m", s / 3600, (s % 3600) / 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

fn panel(buf: &mut Buffer, r: Rect, app: &mut App, pal: &Palette) {
    let now = app.now;
    let n = app.visible.len();
    frame_box(buf, r, pal, &format!("CONTACTS {n}"), false);
    let iw = r.width - 2;
    let ix = r.x + 1;
    let max = r.right() - 1;
    let inner_h = r.height.saturating_sub(2);
    let log_h = (inner_h / 4).clamp(3, 10);
    let card_h: u16 = if app.selected.is_some() { 15 } else { 3 };
    let list_h = inner_h.saturating_sub(log_h + card_h + 2);
    let card_h = if list_h < 4 { inner_h.saturating_sub(log_h + 2 + 4).min(card_h) } else { card_h };
    let list_h = inner_h.saturating_sub(log_h + card_h + 2);
    let wide = iw >= 42;

    // Contact list.
    let mut y = r.y + 1;
    let head = if wide {
        format!("   {:<8} {:<4} {:<3} {:<3}  {:>3} {:>3} {:>5}", "CALLSIGN", "TYPE", "ROL", "ALT", "GS", "BRG", "RNG")
    } else {
        format!("   {:<8} {:<4} {:<3}  {:>3} {:>3} {:>5}", "CALLSIGN", "TYPE", "ALT", "GS", "BRG", "RNG")
    };
    text(buf, ix, y, max, &head, pal.text_dim, false);
    y += 1;
    let mut rows = list_h.saturating_sub(1) as usize;
    if n > rows {
        rows = rows.saturating_sub(1); // the last line says how many more there are
    }
    let sel_i = app.selected_index();
    let offset = match sel_i {
        Some(i) if i >= rows => i + 1 - rows,
        _ => 0,
    };
    let mut hits = vec![];
    for (i, v) in app.visible.iter().enumerate().skip(offset).take(rows) {
        let Some(t) = app.tracks.get(&v.hex) else { continue };
        let selected = sel_i == Some(i);
        let stale = t.is_stale(now);
        let emerg = t.emergency().is_some();
        let ident: String = t.c.short_ident().chars().take(8).collect();
        let typ: String = t.type_column().chars().take(4).collect();
        let alt = t.alt_column();
        let tr = match t.c.vrate {
            Some(v) if v > 400 => '↑',
            Some(v) if v < -400 => '↓',
            _ => ' ',
        };
        let gs = t.c.gs.map(|g| format!("{g:>3.0}")).unwrap_or("  -".into());
        let rng = scope::fmt_nm((v.range * 10.0).round() / 10.0);
        let line = if wide {
            format!("{}{} {ident:<8} {typ:<4} {} {alt}{tr} {gs} {:03.0} {rng:>5}", if selected { '▶' } else { ' ' }, t.info.role.symbol(), t.info.role.code(), v.bearing)
        } else {
            format!("{}{} {ident:<8} {typ:<4} {alt}{tr} {gs} {:03.0} {rng:>5}", if selected { '▶' } else { ' ' }, t.info.role.symbol(), v.bearing)
        };
        let fg = if emerg {
            pal.alert
        } else if t.notable.is_some() && !selected {
            pal.warn
        } else if selected {
            pal.text_hi
        } else if stale {
            pal.text_dim
        } else {
            pal.text
        };
        if selected {
            let pad = format!("{line:<w$}", w = iw as usize);
            text_bg(buf, ix, y, max, &pad, fg, pal.select_bg, true);
        } else {
            text(buf, ix, y, max, &line, fg, false);
        }
        hits.push((ix, y, iw, v.hex.clone()));
        y += 1;
    }
    if n == 0 {
        let msg = if app.snapshots == 0 { "  waiting for the first feed update" } else { "  no military traffic in range" };
        text(buf, ix, y, max, msg, pal.text_dim, false);
        let list_end = r.y + 1 + list_h;
        let mut y = y + 1;
        if app.snapshots > 0 && !app.beyond.is_empty() && y + 1 < list_end {
            text(buf, ix, y, max, "  nearest outside the scope:", pal.text_dim, false);
            y += 1;
            for v in &app.beyond {
                if y >= list_end {
                    break;
                }
                let Some(t) = app.tracks.get(&v.hex) else { continue };
                let ident: String = t.c.short_ident().chars().take(8).collect();
                let typ: String = t.type_column().chars().take(4).collect();
                let line = format!(" {} {ident:<8} {typ:<4} {:03.0}° {:>6} NM", t.info.role.symbol(), v.bearing, scope::fmt_nm(v.range.round()));
                text(buf, ix, y, max, &line, pal.text, false);
                y += 1;
            }
        }
        let best: Vec<_> = app.top.iter().filter(|tp| app.tracks.get(&tp.hex).is_some_and(|t| t.notable.is_some() || t.emergency().is_some())).take(3).collect();
        if app.snapshots > 0 && !best.is_empty() && y + 2 < list_end {
            y += 1;
            text(buf, ix, y, max, "  most notable up now (e: all):", pal.text_dim, false);
            y += 1;
            for tp in best {
                if y >= list_end {
                    break;
                }
                let Some(t) = app.tracks.get(&tp.hex) else { continue };
                let ident: String = t.c.short_ident().chars().take(8).collect();
                let why = crate::rank::why(t.notable, t.emergency().as_deref(), t.info.role);
                let line = format!(" {} {ident:<8} {:>6}NM ", t.info.role.symbol(), scope::fmt_nm(tp.range.round()));
                let x = text(buf, ix, y, max, &line, pal.text, false);
                text(buf, x, y, max, &why, pal.warn, false);
                y += 1;
            }
        }
        if app.snapshots > 0 && app.global_count > 0 && y + 1 < list_end {
            y += (y + 2 < list_end) as u16;
            text(buf, ix, y, max, "  military aircraft up now, by region:", pal.text_dim, false);
            y += 1;
            let mut x = ix + 2;
            for (i, name) in REGIONS.iter().enumerate() {
                let item = format!("{name} {}  ", app.regions[i]);
                let w = item.chars().count() as u16;
                if x + w > max {
                    y += 1;
                    x = ix + 2;
                }
                if y >= list_end {
                    break;
                }
                let c = if app.regions[i] == 0 { pal.text_dim } else { pal.text };
                x = text(buf, x, y, max, &item, c, false);
            }
        }
    } else if n > rows {
        let more = format!("  +{} more · tab scrolls, zoom narrows", n - rows);
        text(buf, ix, y, max, &more, pal.text_dim, false);
    }
    app.list_hits = hits;

    // Track card.
    let card_y = r.y + 1 + list_h;
    let title = if app.follow { "TRACK · FOLLOWING" } else { "TRACK" };
    divider(buf, r, card_y, pal, title, "");
    let mut y = card_y + 1;
    let card_end = card_y + 1 + card_h;
    let line = |buf: &mut Buffer, y: &mut u16, parts: &[(&str, Rgb, bool)]| {
        if *y >= card_end {
            return;
        }
        let mut x = ix + 1;
        for (s, c, b) in parts {
            x = text(buf, x, *y, max, s, *c, *b);
        }
        *y += 1;
    };
    match app.selected.as_ref().and_then(|h| app.tracks.get(h)) {
        None => {
            line(buf, &mut y, &[("no track selected", pal.text_dim, false)]);
            line(buf, &mut y, &[("tab", pal.accent, true), (" next   ", pal.text_dim, false), ("click", pal.accent, true), (" a blip", pal.text_dim, false)]);
        }
        Some(t) if t.c.drone.is_some() => {
            let d = t.c.drone.as_ref().expect("checked");
            let v = app.visible.iter().find(|v| v.hex == t.c.hex);
            let ident = t.c.short_ident();
            let role = format!("{} {}", t.info.role.symbol(), t.info.role.name());
            let gap = (iw as usize).saturating_sub(ident.chars().count() + role.chars().count() + 3);
            line(buf, &mut y, &[(&ident, pal.text_hi, true), (&" ".repeat(gap), pal.text, false), (&role, pal.accent, false)]);
            let mut kind = crate::odid::ua_type_text(d.ua_type).to_string();
            if let Some(m) = crate::osint::drone_maker(&d.id) {
                kind.push_str(&format!(" · {m}"));
            }
            if let Some(c) = d.eu_class.filter(|c| *c > 0) {
                kind.push_str(&format!(" · EU C{}", c - 1));
            }
            line(buf, &mut y, &[(&kind, pal.text, false)]);
            let id = if d.id.is_empty() { "NO ID BROADCAST".to_string() } else { format!("{} {}", crate::odid::id_type_text(d.id_type), d.id) };
            line(buf, &mut y, &[(&id.chars().take(iw as usize - 2).collect::<String>(), pal.text_dim, false)]);
            let op = d.operator_id.as_ref().map(|o| format!("OPR ID {o}")).unwrap_or_else(|| "NO OPERATOR ID".into());
            line(buf, &mut y, &[(&op, pal.text_dim, false)]);
            let mut alt = match t.c.alt {
                Some(crate::feed::Altitude::Ground) => "ON GROUND".to_string(),
                Some(crate::feed::Altitude::Feet(f)) => format!("ALT {:.0} M", f as f64 * 0.3048),
                None => "ALT ---".into(),
            };
            if let Some(h) = d.height_m {
                alt.push_str(&format!("  HGT {h:.0} M {}", if d.height_agl { "AGL" } else { "TKOF" }));
            }
            if let Some(vr) = t.c.vrate.filter(|v| v.abs() >= 20) {
                alt.push_str(&format!("  {}{:.1}", if vr > 0 { '↑' } else { '↓' }, vr as f64 / 196.85));
            }
            let high = t.flags & crate::osint::Flag::High.bit() != 0;
            line(buf, &mut y, &[(&alt, if high { pal.warn } else { pal.text }, false)]);
            let mut spd = format!("SPD {}", t.c.gs.map(|g| format!("{:.1} M/S", g / 1.943_844)).unwrap_or("---".into()));
            if let Some(trk) = t.c.track {
                spd.push_str(&format!("  TRK {trk:03.0}°"));
            }
            line(buf, &mut y, &[(&spd, pal.text, false)]);
            let age = t.pos_age(now);
            let status = crate::odid::status_text(d.status);
            let rssi = d.rssi.map(|r| format!(" {r}dBm")).unwrap_or_default();
            let sc = if d.status >= 3 { pal.alert } else { pal.text };
            line(buf, &mut y, &[(status, sc, d.status >= 3), (&format!("  RID {}{rssi}  AGE {}", d.via, fmt_secs(age)), pal.text_dim, false)]);
            if let Some(v) = v {
                let rng = format!("RNG {}  BRG {:03.0}°  HELD {}", crate::app::fmt_short_range(v.range), v.bearing, fmt_secs(now - t.first_seen));
                line(buf, &mut y, &[(&rng, pal.text, false)]);
                match d.op_pos {
                    Some(op) => {
                        let (r, b) = geo::range_bearing(op, v.pos);
                        let (hr, hb) = geo::range_bearing(app.home, op);
                        let what = if d.op_kind == 0 { "TAKE-OFF" } else { "OPERATOR" };
                        line(buf, &mut y, &[(&format!("{what} {} {:03.0}° FROM YOU", crate::app::fmt_short_range(hr), hb), pal.accent, true)]);
                        line(buf, &mut y, &[(&format!("  DRONE {} {:03.0}° FROM IT", crate::app::fmt_short_range(r), b), pal.text_dim, false)]);
                        if !app.cfg.mask_position {
                            line(buf, &mut y, &[(&format!("  {}", geo::fmt_dm(op)), pal.text_dim, false)]);
                        }
                    }
                    None => line(buf, &mut y, &[("NO OPERATOR POSITION", pal.warn, false)]),
                }
                if app.cfg.mask_position {
                    line(buf, &mut y, &[("POS MASKED", pal.text_dim, false)]);
                } else {
                    line(buf, &mut y, &[(&format!("POS {}", geo::fmt_dm(v.pos)), pal.text_dim, false)]);
                }
            }
            if let Some(sid) = &d.self_id {
                line(buf, &mut y, &[(&format!("SAYS \"{sid}\""), pal.text_dim, false)]);
            }
            intel_lines(buf, &mut y, card_end, ix, max, iw, t, pal);
        }
        Some(t) if t.c.ship.is_some() => {
            let s = t.c.ship.as_ref().expect("checked");
            let v = app.visible.iter().find(|v| v.hex == t.c.hex);
            let ident = t.c.ident();
            let role = format!("{} {}", t.info.role.symbol(), t.info.role.name());
            let gap = (iw as usize).saturating_sub(ident.chars().count() + role.chars().count() + 3);
            line(buf, &mut y, &[(&ident, pal.text_hi, true), (&" ".repeat(gap), pal.text, false), (&role, pal.accent, false)]);
            let kind: String = t.c.desc.clone().unwrap_or_else(|| "AIS TYPE NOT GIVEN".into()).chars().take(iw as usize - 2).collect();
            line(buf, &mut y, &[(&kind, pal.text, false)]);
            let mut ids = format!("MMSI {}", s.mmsi);
            if let Some(c) = &t.c.reg {
                ids.push_str(&format!("  CALL {c}"));
            }
            if let Some(c) = t.country {
                ids.push_str(&format!("  {c}"));
            }
            line(buf, &mut y, &[(&ids, pal.text_dim, false)]);
            let opr = match (&t.c.operator, t.country) {
                (Some(o), _) => format!("OPR {o}"),
                (None, Some(c)) => format!("OPR MILITARY ({c} FLAG)"),
                (None, None) => "OPR MILITARY".into(),
            };
            let opr: String = opr.chars().take(iw as usize - 2).collect();
            line(buf, &mut y, &[(&opr, pal.text_dim, false)]);
            let state = s.nav_status.and_then(crate::naval::nav_status_text).unwrap_or("STATUS NOT GIVEN");
            let mut st = state.to_string();
            if let Some(l) = s.length_m {
                st.push_str(&format!("  {l} M"));
                if let Some(b) = s.beam_m {
                    st.push_str(&format!(" x {b} M"));
                }
            }
            line(buf, &mut y, &[(&st, pal.text, false)]);
            let mut spd = format!("SOG {}", t.c.gs.map(|g| format!("{g:.1} KT")).unwrap_or("---".into()));
            if let Some(trk) = t.c.track {
                spd.push_str(&format!("  COG {trk:03.0}°"));
            }
            if let Some(h) = s.heading {
                spd.push_str(&format!("  HDG {h:03.0}°"));
            }
            line(buf, &mut y, &[(&spd, pal.text, false)]);
            let age = t.pos_age(now);
            let freshness = if t.is_stale(now) { (format!("STALE {}", fmt_secs(age)), pal.warn) } else { (format!("AGE {}", fmt_secs(age)), pal.text_dim) };
            let mut dest = s.dest.as_ref().map(|d| format!("DEST {d}  ")).unwrap_or_default();
            if dest.chars().count() + freshness.0.chars().count() + 6 > iw as usize {
                dest.clear();
            }
            line(buf, &mut y, &[(&dest, pal.text, false), (&format!("{}  ", t.c.source.label()), pal.text_dim, false), (&freshness.0, freshness.1, false)]);
            if let Some(v) = v {
                let held = format!("  HELD {}", fmt_secs(now - t.first_seen));
                let rng = format!("RNG {} NM  BRG {:03.0}°", scope::fmt_nm((v.range * 10.0).round() / 10.0), v.bearing);
                let fits = rng.chars().count() + held.chars().count() < iw as usize - 1;
                line(buf, &mut y, &[(&rng, pal.text, false), (if fits { &held } else { "" }, pal.text_dim, false)]);
                let cpa = match (t.c.gs, t.c.track) {
                    (Some(gs), Some(trk)) => tracks::cpa(v.pos, gs, trk, app.home, t.moving_speed()),
                    _ => None,
                };
                match cpa {
                    Some((d, secs)) if secs < 12.0 * 3600.0 => {
                        let c = if d < app.cfg.alert_radius_nm { pal.warn } else { pal.text };
                        line(buf, &mut y, &[(&format!("CPA {} NM IN {}", scope::fmt_nm((d * 10.0).round() / 10.0), fmt_secs(secs)), c, false)]);
                    }
                    _ => line(buf, &mut y, &[("CPA OPENING / STATIONARY", pal.text_dim, false)]),
                }
                if app.cfg.mask_position {
                    line(buf, &mut y, &[("POS MASKED", pal.text_dim, false)]);
                } else {
                    line(buf, &mut y, &[(&format!("POS {}", geo::fmt_dm(v.pos)), pal.text_dim, false)]);
                    if let Some(m) = crate::mgrs::to_mgrs(v.pos.lat, v.pos.lon) {
                        line(buf, &mut y, &[(&format!("MGRS {m}"), pal.text_dim, false)]);
                    }
                }
            }
            intel_lines(buf, &mut y, card_end, ix, max, iw, t, pal);
        }
        Some(t) => {
            let v = app.visible.iter().find(|v| v.hex == t.c.hex);
            let ident = t.c.ident();
            let role = format!("{} {}", t.info.role.symbol(), t.info.role.name());
            let gap = (iw as usize).saturating_sub(ident.chars().count() + role.chars().count() + 3);
            line(buf, &mut y, &[(&ident, pal.text_hi, true), (&" ".repeat(gap), pal.text, false), (&role, pal.accent, false)]);
            let name: String = t.type_name().to_uppercase().chars().take(iw as usize - 2).collect();
            match t.notable {
                Some(n) if !name.contains(n) => {
                    let name: String = name.chars().take((iw as usize).saturating_sub(n.chars().count() + 5)).collect();
                    line(buf, &mut y, &[(&name, pal.text, false), ("  ", pal.text, false), (&format!("◎ {n}"), pal.warn, true)])
                }
                _ => line(buf, &mut y, &[(&name, pal.text, false)]),
            }
            if let Some(d) = app.doing.get(&t.c.hex) {
                let ident = |h: &str| app.tracks.get(h).map(|x| x.c.short_ident()).unwrap_or_else(|| h.to_uppercase());
                let w: String = d.words(ident).chars().take(iw as usize - 2).collect();
                line(buf, &mut y, &[(&w, pal.accent, true)]);
            }
            let mut ids = format!("HEX {}", t.c.hex.to_uppercase());
            if let Some(reg) = &t.c.reg {
                ids.push_str(&format!("  REG {reg}"));
            }
            if let Some(c) = t.country {
                ids.push_str(&format!("  {c}"));
            }
            if let Some(ty) = &t.c.icao_type {
                ids.push_str(&format!("  {ty}"));
            }
            line(buf, &mut y, &[(&ids, pal.text_dim, false)]);
            let opr = match (&t.c.operator, &t.c.year) {
                (Some(o), Some(yr)) => format!("OPR {} ({yr})", o.to_uppercase()),
                (Some(o), None) => format!("OPR {}", o.to_uppercase()),
                (None, _) if crate::milinfo::is_us_military_block(&t.c.hex) => "OPR US MILITARY".into(),
                _ => "OPR UNKNOWN".into(),
            };
            let opr: String = opr.chars().take(iw as usize - 2).collect();
            line(buf, &mut y, &[(&opr, pal.text_dim, false)]);
            let mut alt = format!("ALT {}", alt_text(t.alt_ft(), t.on_ground()));
            if let Some(vr) = t.c.vrate
                && vr.abs() >= 100
            {
                alt.push_str(&format!(" {}{:+}", if vr > 0 { '↑' } else { '↓' }, vr));
            }
            if let Some(s) = t.c.sel_alt {
                alt.push_str(&format!("  SEL {}", alt_text(Some(s), false)));
            }
            line(buf, &mut y, &[(&alt, pal.text, false)]);
            let mut spd = format!("SPD {}", t.c.gs.map(|g| format!("{g:.0} KT")).unwrap_or("---".into()));
            if let Some(m) = t.c.mach {
                spd.push_str(&format!(" M{m:.2}"));
            }
            if let Some(trk) = t.c.track {
                spd.push_str(&format!("  TRK {trk:03.0}°"));
            }
            line(buf, &mut y, &[(&spd, pal.text, false)]);
            let age = t.pos_age(now);
            let freshness = if t.c.pos_is_last_known {
                ("LAST KNOWN".to_string(), pal.warn)
            } else if t.is_stale(now) {
                (format!("STALE {}", fmt_secs(age)), pal.warn)
            } else {
                (format!("AGE {age:.0}s"), pal.text_dim)
            };
            let sq = t.c.squawk.clone().unwrap_or("----".into());
            let sq_c = if t.emergency().is_some() { pal.alert } else { pal.text };
            line(buf, &mut y, &[("SQK ", pal.text, false), (&sq, sq_c, t.emergency().is_some()), (&format!("  {}  ", t.c.source.label()), pal.text_dim, false), (&freshness.0, freshness.1, false)]);
            if let Some(v) = v {
                let held = format!("  HELD {}", fmt_secs(now - t.first_seen));
                let rng = format!("RNG {} NM  BRG {:03.0}°", scope::fmt_nm((v.range * 10.0).round() / 10.0), v.bearing);
                let fits = rng.chars().count() + held.chars().count() < iw as usize - 1;
                line(buf, &mut y, &[(&rng, pal.text, false), (if fits { &held } else { "" }, pal.text_dim, false)]);
                let cpa = match (t.c.gs, t.c.track) {
                    (Some(gs), Some(trk)) if !t.on_ground() => tracks::cpa(v.pos, gs, trk, app.home, t.moving_speed()),
                    _ => None,
                };
                match cpa {
                    Some((d, secs)) if secs < 3.0 * 3600.0 => {
                        let c = if d < app.cfg.alert_radius_nm { pal.warn } else { pal.text };
                        line(buf, &mut y, &[(&format!("CPA {} NM IN {}", scope::fmt_nm((d * 10.0).round() / 10.0), fmt_secs(secs)), c, false)]);
                    }
                    _ => line(buf, &mut y, &[("CPA OPENING", pal.text_dim, false)]),
                }
                if app.cfg.mask_position {
                    line(buf, &mut y, &[("POS MASKED", pal.text_dim, false)]);
                } else {
                    line(buf, &mut y, &[(&format!("POS {}", geo::fmt_dm(v.pos)), pal.text_dim, false)]);
                    if let Some(m) = crate::mgrs::to_mgrs(v.pos.lat, v.pos.lon) {
                        line(buf, &mut y, &[(&format!("MGRS {m}"), pal.text_dim, false)]);
                    }
                }
            }
            intel_lines(buf, &mut y, card_end, ix, max, iw, t, pal);
            let alts: Vec<i32> = t.hist.iter().filter_map(|h| h.alt).collect();
            if alts.len() >= 2 {
                let spark = sparkline(&alts, iw as usize - 8);
                line(buf, &mut y, &[("PROF ", pal.text_dim, false), (&spark, pal.accent, false)]);
            }
        }
    }

    // Event log.
    let log_y = card_y + 1 + card_h;
    divider(buf, r, log_y, pal, "LOG", "");
    let lines: Vec<_> = app.log.iter().rev().take(log_h as usize).collect();
    for (i, l) in lines.iter().rev().enumerate() {
        let y = log_y + 1 + i as u16;
        if y >= r.bottom() - 1 {
            break;
        }
        let ts = chrono::DateTime::from_timestamp(l.t as i64, 0).map(|d| d.format("%H:%M:%S").to_string()).unwrap_or_default();
        let c = match l.kind {
            EvKind::Emergency => pal.alert,
            EvKind::Close | EvKind::Warn => pal.warn,
            EvKind::New => pal.accent,
            EvKind::Notable => pal.warn,
            EvKind::Activity => pal.accent,
            EvKind::Lost => pal.text_dim,
            EvKind::Info => pal.info,
            EvKind::Watch | EvKind::Flag => pal.warn,
        };
        let mut x = text(buf, ix + 1, y, max, &ts, pal.text_dim, false);
        x = text(buf, x + 1, y, max, l.kind.tag(), c, true);
        let body = if app.cfg.mask_position && l.text.starts_with("AO SET") { "AO SET (MASKED)".to_string() } else { l.text.clone() };
        text(buf, x + 1, y, max, &body, pal.text, false);
    }
}

/// The analyst's lines on a track card: watchlist, flags, what the squawk means, and which
/// feeds and receivers heard it.
#[allow(clippy::too_many_arguments)]
fn intel_lines(buf: &mut Buffer, y: &mut u16, end: u16, ix: u16, max: u16, iw: u16, t: &crate::tracks::Track, pal: &Palette) {
    let mut parts: Vec<(String, Rgb)> = vec![];
    if let Some(w) = &t.watched {
        parts.push((format!("WATCH {}", w.to_uppercase()), pal.warn));
    }
    for f in crate::osint::Flag::of(t.flags) {
        parts.push((f.tag().to_string(), pal.warn));
    }
    if let Some(m) = t.c.squawk.as_deref().and_then(crate::milinfo::squawk_meaning).filter(|_| t.emergency().is_none()) {
        parts.push((format!("SQK {m}"), pal.text));
    }
    if !parts.is_empty() && *y < end {
        let mut x = ix + 1;
        for (i, (p, c)) in parts.iter().enumerate() {
            if i > 0 {
                x = text(buf, x, *y, max, " · ", pal.text_dim, false);
            }
            x = text(buf, x, *y, max, p, *c, true);
        }
        *y += 1;
    }
    let via = crate::feed::FeedId::names_of(t.c.feeds);
    if !via.is_empty() && *y < end {
        let s: String = format!("VIA {via}").chars().take(iw as usize - 2).collect();
        text(buf, ix + 1, *y, max, &s, pal.text_dim, false);
        *y += 1;
    }
}

fn center_box(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2));
    let h = h.min(area.height.saturating_sub(2));
    Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h)
}

fn overlay(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette) {
    match &app.overlay {
        Overlay::None => {}
        Overlay::Help => help(buf, area, app, pal),
        Overlay::Layers => layers(buf, area, app, pal),
        Overlay::Input { kind, text: t, error } => input(buf, area, app, pal, kind, t, error.as_deref()),
        Overlay::Intro { start } => intro(buf, area, app, pal, app.now - start),
        Overlay::Notable { since } => notable(buf, area, app, pal, *since),
        Overlay::Stats => stats(buf, area, app, pal),
        Overlay::Lookup { hex } => lookup(buf, area, app, pal, hex),
    }
}

fn lookup(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette, hex: &str) {
    let Some(t) = app.tracks.get(hex) else { return };
    let links = crate::osint::links(&t.c, t.estimate(app.now));
    let r = center_box(area, 96, links.len() as u16 + 9);
    frame_box(buf, r, pal, &format!("LOOK UP · {}", t.c.ident()), true);
    let max = r.right() - 2;
    let mut y = r.y + 2;
    let names = crate::osint::names(&t.c).join("  ");
    text(buf, r.x + 3, y, max, &format!("goes by  {names}"), pal.text_dim, false);
    y += 2;
    for (i, (what, url)) in links.iter().enumerate() {
        let x = text(buf, r.x + 3, y, max, &format!("{} ", i + 1), pal.accent, true);
        let x = text(buf, x, y, max, &format!("{what:<22}"), pal.text, false);
        let shown: String = url.chars().take((max.saturating_sub(x)) as usize).collect();
        text(buf, x, y, max, &shown, pal.text_dim, false);
        y += 1;
    }
    y += 1;
    text(buf, r.x + 3, y, max, "a number opens it in your browser · y copies them all · other keys close", pal.text_dim, false);
    text(buf, r.x + 3, y + 1, max, "opening a link tells that site which contact you're looking at, not where you are", pal.text_dim, false);
}

fn help(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette) {
    let r = center_box(area, 80, 42);
    frame_box(buf, r, pal, "PICKET · KEYS", true);
    let keys: &[(&str, &str)] = &[
        ("+ - [ ] wheel", "zoom the range in and out"),
        ("arrows, drag", "pan (shift: further); c recentres on home"),
        ("tab n / N", "next / previous track, nearest first"),
        ("click", "select the blip or list row under the mouse"),
        ("enter / f", "centre on the selected track / follow it"),
        ("esc", "clear the filter, then the selection"),
        ("g", "go to an address, a place, or lat, lon"),
        ("/", "filter: callsign, name, type, role, country, AIR, SEA, UAS"),
        ("a", "ships: enter your free aisstream.io key"),
        ("l", "data tags: full, brief, off"),
        ("m", "map layers, and aircraft / ships on or off"),
        ("s  < >", "sweep on/off, slower / faster"),
        ("o", "open scope: draw past the circle to the edges"),
        ("t", "next colour theme (omarchy follows your desktop)"),
        ("e", "most notable: top contacts now, top sightings today"),
        ("r", "replay the last day near you, sped up (space, ←→, < >)"),
        ("i", "intel: 30 days of sightings, busiest hours, top types"),
        ("O  y", "look the selected contact up (OSINT links) / copy its first link"),
        ("w  x", "watchlist the selected contact / export the scope (KML, GeoJSON, CSV)"),
        ("b  p  P", "alert bell, side panel, mask your position"),
        ("q", "quit (settings are saved)"),
    ];
    let mut y = r.y + 2;
    let max = r.right() - 2;
    let last = r.bottom().saturating_sub(3);
    for (k, what) in keys {
        if y > last {
            break;
        }
        let x = text(buf, r.x + 3, y, max, &format!("{k:<15}"), pal.accent, true);
        text(buf, x + 1, y, max, what, pal.text, false);
        y += 1;
    }
    y += 1;
    if y + 4 > last {
        text(buf, r.x + 3, r.bottom() - 2, max, "(make the window taller for the legend) · any key closes", pal.text_dim, false);
        return;
    }
    text(buf, r.x + 3, y, max, "SYMBOLS", pal.text_hi, true);
    for sea in [false, true] {
        y += 1;
        let mut x = text(buf, r.x + 3, y, max, if sea { "ships     " } else { "aircraft  " }, pal.text_dim, false);
        for role in Role::ALL.into_iter().filter(|r| r.is_sea() == sea) {
            let item = format!("{} {}  ", role.symbol(), role.code());
            if x + item.chars().count() as u16 > max {
                y += 1;
                x = r.x + 13;
            }
            let c = if sea { pal.blip.mix(pal.info, 0.5) } else { pal.blip };
            let nx = text(buf, x, y, max, &role.symbol().to_string(), c, true);
            x = text(buf, nx, y, max, &format!(" {}  ", role.code()), pal.text_dim, false);
        }
    }
    y += 1;
    let legend = "⌂ home  ⊕ military airfield  · city  [◆] selected  ↗ off-scope  ▵ drone operator";
    text(buf, r.x + 3, y, max, legend, pal.text_dim, false);
    y += 1;
    text(buf, r.x + 3, y, max, "tags: CALLSIGN TYPE / ALT(100s ft)↑↓ SPEED(kt) · ships: NAME ROLE / KT", pal.text_dim, false);
    y += 2;
    if y > last {
        text(buf, r.x + 3, r.bottom() - 2, max, "any key closes", pal.text_dim, false);
        return;
    }
    text(buf, r.x + 3, y, max, "DATA LINK", pal.text_hi, true);
    for st in &app.statuses {
        y += 1;
        if y > last {
            break;
        }
        let x = text(buf, r.x + 3, y, max, &format!("{:<12}", st.id.name()), pal.accent, true);
        let what = match st.id {
            FeedId::RemoteId => "drones",
            FeedId::SdrAdsb => "aircraft kept",
            id if id.is_sea() => "military ships",
            _ => "military aircraft",
        };
        let (line, c) = if st.error.as_deref() == Some(crate::ships::CONNECTING) {
            ("CONNECTING…".to_string(), pal.text_dim)
        } else if st.error.as_deref() == Some(crate::ships::NO_KEY) {
            ("NO KEY  press a · it's free at aisstream.io".to_string(), pal.warn)
        } else if st.idle {
            (st.detail.clone().unwrap_or_else(|| "idle".into()), pal.text_dim)
        } else if st.ok {
            let mut l = format!("OK   {} {what}", st.count);
            if st.latency_ms > 0 {
                l.push_str(&format!(", {} ms", st.latency_ms));
            }
            if let Some(d) = &st.detail
                && !(app.cfg.mask_position && d.contains("area"))
            {
                l.push_str(&format!(" · {d}"));
            }
            (l, pal.text)
        } else {
            let since = st.last_ok.map(|t| format!(", last good {:.0}s ago", (app.now - t).max(0.0))).unwrap_or_default();
            let retry = st.detail.as_ref().map(|d| format!(" · {d}")).unwrap_or_default();
            match st.error.as_deref() {
                Some(e) if e.starts_with("RATE LIMITED") => (format!("WAIT {e} · daily request limit{since}"), pal.warn),
                e => (format!("DOWN {}{since}{retry}", e.unwrap_or_default()), pal.alert),
            }
        };
        let line: String = line.chars().take((max - x) as usize).collect();
        text(buf, x, y, max, &line, c, false);
    }
    if app.global_count > 0 && y < last {
        y += 1;
        let mut x = text(buf, r.x + 3, y, max, "aircraft up now:", pal.text_dim, false);
        for (name, n) in REGIONS.iter().zip(app.regions) {
            let item = format!(" {name} {n}");
            let w = item.chars().count() as u16;
            if x + w > max {
                y += 1;
                if y > last {
                    break;
                }
                x = r.x + 3 + 16;
            }
            x = text(buf, x, y, max, &item, if n > 0 { pal.text } else { pal.text_dim }, false);
        }
    }
    if app.demo && y < last {
        y += 1;
        text(buf, r.x + 3, y, max, "simulator: invented traffic, not real aircraft", pal.warn, false);
    }
    text(buf, r.x + 3, r.bottom() - 2, max, "any key closes", pal.text_dim, false);
}

fn hhmm(t: f64) -> String {
    chrono::DateTime::from_timestamp(t as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default()
}

fn notable(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette, since: f64) {
    let r = center_box(area, 92, 34);
    frame_box(buf, r, pal, "MOST NOTABLE", true);
    let max = r.right() - 2;
    let last = r.bottom().saturating_sub(3);
    let x0 = r.x + 3;
    let mut y = r.y + 2;
    let room = (last.saturating_sub(y) as usize).saturating_sub(6);
    let (now_rows, day_rows) = (room / 2, room - room / 2);

    text(buf, x0, y, max, "UP NOW, WORLDWIDE", pal.text_hi, true);
    text(buf, x0 + 19, y, max, "ranked: emergencies, rare and strategic types, role, how close", pal.text_dim, false);
    y += 1;
    text(buf, x0, y, max, &format!("      {:<10} {:<4} {:>3}  {:<5} {:>10} {:>4}  {:<14} WHY", "CALLSIGN", "TYPE", "SCR", "ALT", "RANGE", "BRG", "WHERE"), pal.text_dim, false);
    y += 1;
    let mut shown = 0;
    for tp in &app.top {
        if shown >= now_rows || y > last {
            break;
        }
        let Some(t) = app.tracks.get(&tp.hex) else { continue };
        shown += 1;
        let ident: String = t.c.ident().chars().take(10).collect();
        let typ: String = t.type_column().chars().take(4).collect();
        let doing = app.doing.get(&tp.hex).and_then(|d| d.tag());
        let why = match (&doing, t.notable, t.emergency()) {
            (Some(d), None, None) => format!("{} · {}", t.info.role.name(), match d.as_str() { "AAR" => "REFUELLING", "ORB" => "ORBITING", _ => "FORMATION" }),
            _ => crate::rank::why(t.notable, t.emergency().as_deref(), t.info.role),
        };
        let hot = t.notable.is_some() || t.emergency().is_some();
        let c = if t.emergency().is_some() { pal.alert } else if hot { pal.warn } else { pal.text };
        let place = REGIONS[crate::app::region_of(t.c.pos.unwrap_or(app.home))];
        let row = format!("{:>2}. {} {ident:<10} {typ:<4} {:>3}  {:<5} {:>7} NM {:03.0}°  {place:<14} ", shown, t.info.role.symbol(), tp.score, t.alt_column(), scope::fmt_nm(tp.range.round()), tp.bearing);
        let x = text(buf, x0, y, max, &row, pal.text, false);
        text(buf, x, y, max, &why, c, hot);
        y += 1;
    }
    if shown == 0 {
        text(buf, x0, y, max, if app.snapshots == 0 { "waiting for the first feed update" } else { "nothing up" }, pal.text_dim, false);
        y += 1;
    }

    y += 1;
    let radius = app.cfg.log_radius_nm;
    let hist: Vec<_> = app.history.iter().filter(|s| s.last >= since).cloned().collect();
    let title = format!("SEEN WITHIN {} NM, LAST 24 H", scope::fmt_nm(radius));
    text(buf, x0, y, max, &title, pal.text_hi, true);
    let note = format!("{} sightings", hist.len());
    right(buf, max, y, &note, pal.text_dim, false);
    y += 1;
    text(buf, x0, y, max, &format!("    {:<10} {:<4} {:>3}  {:<5} {:>8} {:>4}  {:<12} WHY", "CALLSIGN", "TYPE", "SCR", "ALT", "CLOSEST", "BRG", "WHEN"), pal.text_dim, false);
    y += 1;
    let mut ranked: Vec<_> = hist.iter().map(|s| (crate::rank::sighting_score(s, radius), s)).collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.last.total_cmp(&a.1.last)));
    if ranked.is_empty() {
        let why = if radius <= 0.0 { "the sightings log is off (log_radius_nm = 0)" } else if !app.home_set { "set your AO (g) to start the log" } else { "nothing yet: keep picket open, or run `picket watch` in the background" };
        text(buf, x0, y, max, why, pal.text_dim, false);
    }
    for (i, (score, s)) in ranked.iter().take(day_rows).enumerate() {
        if y > last {
            break;
        }
        let ident: String = s.ident.chars().take(10).collect();
        let typ: String = s.typ.clone().unwrap_or_else(|| if s.is_sea() { "SHIP".into() } else { s.role.clone() }).chars().take(4).collect();
        let alt = match s.min_alt {
            Some(a) if !s.is_sea() => format!("{:03}", (a.max(0) + 50) / 100),
            _ => "   ".into(),
        };
        let open = app.recorder.open.contains_key(&s.id) || app.recorder.open.values().any(|o| o.id == s.id);
        let when = if open { format!("{}-now ", hhmm(s.first)) } else { format!("{}-{}", hhmm(s.first), hhmm(s.last)) };
        let row = format!("{:>2}. {ident:<10} {typ:<4} {:>3}  {alt:<5} {:>5} NM {:03.0}°  {when:<12} ", i + 1, score, scope::fmt_nm((s.min_nm * 10.0).round() / 10.0), s.min_brg);
        let hot = s.notable.is_some() || s.emergency.is_some();
        let c = if s.emergency.is_some() { pal.alert } else if hot { pal.warn } else { pal.text_dim };
        let x = text(buf, x0, y, max, &row, pal.text, false);
        text(buf, x, y, max, &crate::rank::why_sighting(s), c, hot);
        y += 1;
    }
    text(buf, x0, r.bottom() - 2, max, "closest approach shown · picket log for the full list · any key closes", pal.text_dim, false);
}

fn stats(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette) {
    let r = center_box(area, 92, 34);
    frame_box(buf, r, pal, "INTEL · LAST 30 DAYS", true);
    let st = crate::stats::compute(&app.history, app.now);
    let max = r.right() - 2;
    let x0 = r.x + 3;
    let mut y = r.y + 2;
    let radius = scope::fmt_nm(app.cfg.log_radius_nm);
    if st.total == 0 {
        text(buf, x0, y, max, &format!("no sightings within {radius} NM yet."), pal.text, false);
        text(buf, x0, y + 2, max, "the log fills while this scope is open, or around the clock with:", pal.text_dim, false);
        text(buf, x0 + 2, y + 3, max, "picket watch --install", pal.accent, true);
        text(buf, x0, r.bottom() - 2, max, "any key closes", pal.text_dim, false);
        return;
    }
    let head = format!("{} SIGHTINGS WITHIN {radius} NM", st.total);
    let x = text(buf, x0, y, max, &head, pal.text_hi, true);
    text(buf, x + 2, y, max, &format!("{} air · {} sea · {} different · 24 h {} · 7 d {}", st.air, st.sea, st.unique, st.last_day, st.last_week), pal.text_dim, false);
    y += 2;

    // When: a bar per hour of the day, the current hour and the busiest picked out.
    text(buf, x0, y, max, "BY HOUR OF DAY", pal.text_hi, true);
    if let Some(b) = crate::stats::busiest_hour(&st) {
        right(buf, max, y, &format!("busiest {b:02}:00-{:02}:00", (b + 1) % 24), pal.warn, false);
    }
    y += 1;
    let now_h = chrono::Local::now().format("%H").to_string().parse::<usize>().unwrap_or(0);
    let busiest = crate::stats::busiest_hour(&st);
    let rows = crate::stats::bars(&st.by_hour, 6);
    for row in &rows {
        for (h, ch) in row.chars().enumerate() {
            let c = if Some(h) == busiest { pal.warn } else if h == now_h { pal.text_hi } else { pal.accent };
            let s: String = [ch, ch].iter().collect();
            text(buf, x0 + 4 + h as u16 * 3, y, max, &s, c, false);
        }
        y += 1;
    }
    for h in (0..24).step_by(3) {
        let c = if h == now_h / 3 * 3 { pal.text } else { pal.text_dim };
        text(buf, x0 + 4 + h as u16 * 3, y, max, &format!("{h:02}"), c, false);
    }
    text(buf, x0 + 4 + now_h as u16 * 3, y + 1, max, "▲now", pal.text_hi, false);
    y += 3;

    // Left: weekdays. Right: types, flags, callsigns.
    let top_y = y;
    text(buf, x0, y, max, "BY WEEKDAY", pal.text_hi, true);
    y += 1;
    let wmax = st.by_weekday.iter().copied().max().unwrap_or(1).max(1);
    for (i, d) in crate::stats::WEEKDAYS.iter().enumerate() {
        let n = st.by_weekday[i];
        let w = (n * 24).div_ceil(wmax);
        let x = text(buf, x0, y, max, &format!("{d} "), pal.text_dim, false);
        let x = text(buf, x, y, max, &"█".repeat(w), pal.accent, false);
        text(buf, x + 1, y, max, &n.to_string(), pal.text, false);
        y += 1;
    }
    let cx = x0 + 40;
    let mut ry = top_y;
    for (title, v) in [("TYPES", &st.types), ("FLAGS", &st.countries), ("CALLSIGNS", &st.callsigns)] {
        let x = text(buf, cx, ry, max, &format!("{title:<10}"), pal.text_hi, true);
        let items: Vec<String> = v.iter().map(|(k, n)| format!("{k} {n}")).collect();
        let line: String = items.join("  ").chars().take((max - x) as usize).collect();
        text(buf, x, ry, max, if line.is_empty() { "-" } else { &line }, pal.text, false);
        ry += 2;
    }
    y = y.max(ry) + 1;
    let fmt_t = |t: f64| chrono::DateTime::from_timestamp(t as i64, 0).map(|d| d.with_timezone(&chrono::Local).format("%a %d %b %H:%M").to_string()).unwrap_or_default();
    if let Some(c) = &st.closest
        && y < r.bottom() - 3
    {
        let x = text(buf, x0, y, max, "CLOSEST   ", pal.text_hi, true);
        let alt = c.min_alt.filter(|_| !c.is_sea()).map(|a| format!(" at {}", alt_text(Some(a), a == 0))).unwrap_or_default();
        text(buf, x, y, max, &format!("{} {} {:.1} NM {:03.0}°{alt} · {}", c.ident, c.typ.clone().unwrap_or_else(|| c.role.clone()), c.min_nm, c.min_brg, fmt_t(c.first)), pal.text, false);
        y += 1;
    }
    for s in &st.notable {
        if y >= r.bottom() - 2 {
            break;
        }
        let x = text(buf, x0, y, max, "RARE      ", pal.warn, true);
        text(buf, x, y, max, &format!("{} {} {:.0} NM · {}", s.ident, crate::rank::why_sighting(s), s.min_nm, fmt_t(s.first)), pal.text, false);
        y += 1;
    }
    text(buf, x0, r.bottom() - 2, max, "picket stats prints this · any key closes", pal.text_dim, false);
}

fn layers(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette) {
    let r = center_box(area, 46, 24);
    frame_box(buf, r, pal, "MAP LAYERS", true);
    let l = &app.cfg.layers;
    let items = [
        ("coastlines & lakes", l.coast),
        ("country borders", l.borders),
        ("state & province lines", l.states),
        ("cities", l.cities),
        ("military airfields", l.bases),
        ("range rings", l.rings),
        ("history trails", l.trails),
        ("velocity vectors", l.vectors),
        ("aircraft", l.aircraft),
        ("ships", l.ships),
        ("US military installations ▪", l.installations),
        ("civil drones (Remote ID)", l.drones),
    ];
    let max = r.right() - 2;
    for (i, (name, on)) in items.iter().enumerate() {
        let y = r.y + 2 + i as u16;
        let key = match i {
            10 => "u".to_string(),
            11 => "d".to_string(),
            _ => ((i + 1) % 10).to_string(),
        };
        let x = text(buf, r.x + 3, y, max, &format!("{key} "), pal.accent, true);
        let x = text(buf, x, y, max, if *on { "[■] " } else { "[ ] " }, if *on { pal.accent } else { pal.text_dim }, true);
        text(buf, x, y, max, name, if *on { pal.text } else { pal.text_dim }, false);
    }
    let y0 = r.y + 3 + items.len() as u16;
    text(buf, r.x + 3, y0, max, "LOOK", pal.text_hi, true);
    let look = [
        ('l', "filled land", app.cfg.land_fill),
        ('c', "CRT face & scanlines", app.cfg.crt),
        ('h', "trails coloured by height", app.cfg.alt_colors),
        ('e', "ripples, lock-on, bloom", app.cfg.effects),
        ('n', "day/night on wide views", app.cfg.daynight),
    ];
    for (i, (k, name, on)) in look.iter().enumerate() {
        let y = y0 + 1 + i as u16;
        let x = text(buf, r.x + 3, y, max, &format!("{k} "), pal.accent, true);
        let x = text(buf, x, y, max, if *on { "[■] " } else { "[ ] " }, if *on { pal.accent } else { pal.text_dim }, true);
        text(buf, x, y, max, name, if *on { pal.text } else { pal.text_dim }, false);
    }
    text(buf, r.x + 3, r.bottom() - 2, max, "0-9 / letters toggle · other keys close", pal.text_dim, false);
}

fn input(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette, kind: &InputKind, t: &str, error: Option<&str>) {
    let r = center_box(area, 80, 11);
    let (title, prompt, hint) = match kind {
        InputKind::Goto => (
            if app.home_set { "SET AREA OF OPERATIONS" } else { "WELCOME · SET YOUR AREA OF OPERATIONS" },
            "Address, town, or lat, lon:",
            if app.home_set { "enter to look it up · esc to cancel" } else { "enter to look it up · esc for a CONUS overview" },
        ),
        InputKind::Filter => ("FILTER TRACKS", "Show only tracks matching (callsign, name, type, role, country, AIR, SEA):", "enter to apply · empty clears it · esc to cancel"),
        InputKind::AisKey => (
            "SHIPS · AISSTREAM.IO KEY",
            if app.cfg.aisstream_key.is_some() { "Paste a new aisstream.io API key (enter on empty removes yours):" } else { "Paste your aisstream.io API key:" },
            "enter saves it · esc to cancel",
        ),
    };
    frame_box(buf, r, pal, title, true);
    let max = r.right() - 2;
    text(buf, r.x + 3, r.y + 2, max, prompt, pal.text, false);
    let field_w = (r.width - 6) as usize;
    let shown: String = {
        let chars: Vec<char> = t.chars().collect();
        let start = chars.len().saturating_sub(field_w - 2);
        chars[start..].iter().collect()
    };
    let cursor = if (app.now * 2.0) as i64 % 2 == 0 { "█" } else { " " };
    let x = text_bg(buf, r.x + 3, r.y + 4, max, &format!("> {shown}"), pal.text_hi, pal.select_bg, true);
    let x = text_bg(buf, x, r.y + 4, max, cursor, pal.accent, pal.select_bg, false);
    let rest = (r.x + 3 + field_w as u16).saturating_sub(x);
    text_bg(buf, x, r.y + 4, max, &" ".repeat(rest as usize), pal.text, pal.select_bg, false);
    if app.geocoding {
        let dots = ".".repeat(((app.now * 3.0) as usize) % 4);
        text(buf, r.x + 3, r.y + 6, max, &format!("LOCATING{dots}"), pal.accent, true);
    } else if let Some(e) = error {
        let e: String = e.chars().take(field_w).collect();
        text(buf, r.x + 3, r.y + 6, max, &e, pal.alert, false);
    } else if *kind == InputKind::Goto {
        text(buf, r.x + 3, r.y + 6, max, "e.g. Colorado Springs, CO   ·   39.74, -104.99   ·   38°53'N 77°02'W", pal.text_dim, false);
    } else if *kind == InputKind::AisKey {
        text(buf, r.x + 3, r.y + 6, max, "Free: sign in at aisstream.io with GitHub, open API Keys, create one.", pal.text_dim, false);
    }
    if *kind == InputKind::Goto {
        text(buf, r.x + 3, r.y + 7, max, "Looked up once on OpenStreetMap; the result is kept only on this PC.", pal.text_dim, false);
    } else if *kind == InputKind::AisKey {
        text(buf, r.x + 3, r.y + 7, max, "Kept only in your picket settings. aisstream sees 10° squares, not you.", pal.text_dim, false);
    }
    text(buf, r.x + 3, r.bottom() - 2, max, hint, pal.text_dim, false);
}

fn intro(buf: &mut Buffer, area: Rect, app: &App, pal: &Palette, t: f64) {
    let r = center_box(area, 58, 18);
    frame_box(buf, r, pal, "", true);
    let max = r.right() - 1;
    let lx = r.x + (r.width.saturating_sub(44)) / 2;
    for (i, row) in LOGO.iter().enumerate() {
        if t > i as f64 * 0.06 {
            text(buf, lx, r.y + 1 + i as u16, max, row, pal.accent, true);
        }
    }
    let sub = format!("MIL AIR + SEA SURVEILLANCE SCOPE · v{}", env!("CARGO_PKG_VERSION"));
    if t > 0.4 {
        let x = r.x + (r.width.saturating_sub(sub.chars().count() as u16)) / 2;
        text(buf, x, r.y + 8, max, &sub, pal.text_dim, false);
    }
    let pts: usize = app.map.detail.iter().map(|l| l.pts.len()).sum();
    let feeds = if app.demo { "SIMULATOR".to_string() } else { app.cfg.feeds.iter().map(|f| f.to_uppercase()).collect::<Vec<_>>().join(" + ") };
    let feed_ok = app.demo || app.snapshots > 0;
    let ao = if app.cfg.mask_position { "MASKED".into() } else { app.home_label.to_uppercase() };
    let (sea, sea_ok) = if app.demo {
        ("SIMULATOR".to_string(), true)
    } else if app.ships.is_none() {
        ("OFF".to_string(), true)
    } else if app.cfg.ais_key().is_some() {
        ("AISSTREAM".to_string(), app.statuses.iter().any(|s| s.id == FeedId::AisStream && s.ok))
    } else {
        ("NO KEY: PRESS a".to_string(), false)
    };
    let steps: [(f64, String, String, bool); 5] = [
        (0.6, "CARTOGRAPHY".into(), format!("{:.2}M PTS", pts as f64 / 1e6), true),
        (0.9, "AREA OF OPS".into(), ao, true),
        (1.2, "AIR LINK".into(), feeds, feed_ok),
        (1.35, "SEA LINK".into(), sea, sea_ok),
        (1.5, "SWEEP".into(), format!("{:.1} S / {:.0} RPM", app.cfg.sweep_seconds, 60.0 / app.cfg.sweep_seconds), true),
    ];
    for (i, (at, what, val, ok)) in steps.iter().enumerate() {
        if t < *at {
            continue;
        }
        let y = r.y + 10 + i as u16;
        let label = format!("> {what} ");
        let dots_w = 22usize.saturating_sub(label.chars().count());
        let x = text(buf, r.x + 4, y, max, &label, pal.text, false);
        let x = text(buf, x, y, max, &".".repeat(dots_w), pal.text_dim, false);
        let val: String = val.chars().take(20).collect();
        let x = text(buf, x + 1, y, max, &val, pal.text_hi, false);
        let (st, c) = if *ok { ("OK", pal.accent) } else { ("...", pal.warn) };
        right(buf, max - 3, y, st, c, true);
        let _ = x;
    }
    if t > 1.85 {
        let msg = "RADAR ONLINE";
        let blink = (t * 4.0) as i64 % 2 == 0;
        let x = r.x + (r.width.saturating_sub(msg.chars().count() as u16)) / 2;
        text(buf, x, r.y + 16, max, msg, if blink { pal.text_hi } else { pal.accent }, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_rows_line_up() {
        let w = LOGO[0].chars().count();
        assert!(LOGO.iter().all(|r| r.chars().count() == w));
    }

    #[test]
    fn sparkline_scales_to_its_range() {
        assert_eq!(sparkline(&[0, 1000, 2000], 10), "▁▅█");
        assert_eq!(sparkline(&[5000, 5000], 10), "▁▁", "flat stays flat");
        assert_eq!(sparkline(&[1, 2, 3, 4], 2).chars().count(), 2, "keeps the newest");
    }

    #[test]
    fn durations() {
        assert_eq!(fmt_secs(252.0), "4:12");
        assert_eq!(fmt_secs(3725.0), "1h02m");
    }
}
