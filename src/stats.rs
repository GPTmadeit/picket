//! What the sightings log says over time: when the sky near you is busiest, what flies by,
//! from where, and the closest pass. Shown by `i` in the scope and by `picket stats`.

use crate::sightings::Sighting;
use chrono::{Datelike, Local, TimeZone, Timelike};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stats {
    pub total: usize,
    pub last_day: usize,
    pub last_week: usize,
    pub unique: usize,
    pub air: usize,
    pub sea: usize,
    /// Sightings by local hour of day (by when each one started).
    pub by_hour: [usize; 24],
    /// Monday first.
    pub by_weekday: [usize; 7],
    pub types: Vec<(String, usize)>,
    pub countries: Vec<(String, usize)>,
    /// Callsign prefixes ("RCH", "SHELL"): the squadrons and missions that come by.
    pub callsigns: Vec<(String, usize)>,
    pub notable: Vec<Sighting>,
    pub closest: Option<Sighting>,
    /// Days the log covers.
    pub days: f64,
}

pub const WEEKDAYS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

/// "RCH871" -> "RCH", "SHELL71" -> "SHELL"; ship names and bare hexes don't count.
pub fn callsign_prefix(s: &Sighting) -> Option<String> {
    if s.is_sea() || s.ident.eq_ignore_ascii_case(&s.id) {
        return None;
    }
    let p: String = s.ident.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
    (p.len() >= 2 && p.len() < s.ident.len()).then_some(p)
}

fn top(m: HashMap<String, usize>, n: usize) -> Vec<(String, usize)> {
    let mut v: Vec<(String, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(n);
    v
}

pub fn compute(v: &[Sighting], now: f64) -> Stats {
    let mut st = Stats { total: v.len(), ..Default::default() };
    let (mut types, mut countries, mut calls) = (HashMap::new(), HashMap::new(), HashMap::new());
    let mut ids = HashSet::new();
    let mut oldest = now;
    for s in v {
        ids.insert(s.id.as_str());
        oldest = oldest.min(s.first);
        st.last_day += (now - s.last < 86400.0) as usize;
        st.last_week += (now - s.last < 7.0 * 86400.0) as usize;
        if s.is_sea() {
            st.sea += 1;
        } else {
            st.air += 1;
        }
        if let Some(t) = Local.timestamp_opt(s.first as i64, 0).single() {
            st.by_hour[t.hour() as usize] += 1;
            st.by_weekday[t.weekday().num_days_from_monday() as usize] += 1;
        }
        let ty = s.typ.clone().unwrap_or_else(|| if s.is_sea() { s.role.clone() } else { "?".into() });
        *types.entry(ty).or_insert(0) += 1;
        if let Some(c) = &s.country {
            *countries.entry(c.clone()).or_insert(0) += 1;
        }
        if let Some(p) = callsign_prefix(s) {
            *calls.entry(p).or_insert(0) += 1;
        }
        if s.notable.is_some() || s.emergency.is_some() {
            st.notable.push(s.clone());
        }
        if st.closest.as_ref().is_none_or(|c| s.min_nm < c.min_nm) {
            st.closest = Some(s.clone());
        }
    }
    st.unique = ids.len();
    st.types = top(types, 6);
    st.countries = top(countries, 6);
    st.callsigns = top(calls, 6);
    st.notable.sort_by(|a, b| b.last.total_cmp(&a.last));
    st.notable.truncate(5);
    st.days = ((now - oldest) / 86400.0).max(0.0);
    st
}

/// Rows of a vertical bar chart, top row first, `height` rows high, one column per value.
pub fn bars(vals: &[usize], height: usize) -> Vec<String> {
    const EIGHTHS: [char; 9] = [' ', '▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let max = vals.iter().copied().max().unwrap_or(0).max(1) as f64;
    (0..height)
        .map(|row| {
            let floor = (height - 1 - row) as f64;
            vals.iter()
                .map(|&v| {
                    let h = v as f64 / max * height as f64;
                    let part = ((h - floor) * 8.0).round().clamp(0.0, 8.0) as usize;
                    if v > 0 && row == height - 1 && part == 0 { '▁' } else { EIGHTHS[part] }
                })
                .collect()
        })
        .collect()
}

pub fn busiest_hour(st: &Stats) -> Option<usize> {
    let (h, n) = st.by_hour.iter().enumerate().max_by_key(|(_, n)| **n)?;
    (*n > 0).then_some(h)
}

/// `picket stats`.
pub fn print(cfg: &crate::config::Config, days: f64) {
    let now = crate::now();
    let v = crate::sightings::recent(now - days * 86400.0);
    let st = compute(&v, now);
    let mut out = String::new();
    use std::fmt::Write as _;
    let _ = writeln!(out, "{} sightings within {} NM over the last {:.0} days ({} aircraft, {} ships, {} different)", st.total, crate::scope::fmt_nm(cfg.log_radius_nm), days, st.air, st.sea, st.unique);
    if st.total == 0 {
        let _ = writeln!(out, "the log fills while the scope or `picket watch` is running");
        print!("{out}");
        return;
    }
    let _ = writeln!(out, "last 24 h: {} · last 7 days: {}", st.last_day, st.last_week);
    let _ = writeln!(out, "\nBY HOUR (local)");
    for row in bars(&st.by_hour, 5) {
        let spaced: String = row.chars().flat_map(|c| [c, c, ' ']).collect();
        let _ = writeln!(out, "  {spaced}");
    }
    let _ = writeln!(out, "  {}", (0..24).map(|h| format!("{h:02} ")).collect::<String>());
    if let Some(h) = busiest_hour(&st) {
        let _ = writeln!(out, "  busiest: {h:02}:00-{:02}:00", (h + 1) % 24);
    }
    let wd: Vec<String> = WEEKDAYS.iter().zip(st.by_weekday).map(|(d, n)| format!("{d} {n}")).collect();
    let _ = writeln!(out, "\nBY DAY  {}", wd.join(" · "));
    let list = |v: &[(String, usize)]| v.iter().map(|(k, n)| format!("{k} {n}")).collect::<Vec<_>>().join(" · ");
    let _ = writeln!(out, "TYPES   {}", list(&st.types));
    let _ = writeln!(out, "FLAGS   {}", list(&st.countries));
    let _ = writeln!(out, "CALLS   {}", list(&st.callsigns));
    if let Some(c) = &st.closest {
        let when = Local.timestamp_opt(c.first as i64, 0).single().map(|t| t.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
        let _ = writeln!(out, "CLOSEST {} {} {:.1} NM, {when}", c.ident, c.typ.clone().unwrap_or_default(), c.min_nm);
    }
    for s in &st.notable {
        let when = Local.timestamp_opt(s.first as i64, 0).single().map(|t| t.format("%m-%d %H:%M").to_string()).unwrap_or_default();
        let _ = writeln!(out, "RARE    {when} {} {} {:.0} NM", s.ident, crate::rank::why_sighting(s), s.min_nm);
    }
    use std::io::Write as _;
    let _ = std::io::stdout().write_all(out.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, ident: &str, first: f64, min: f64) -> Sighting {
        Sighting {
            id: id.into(),
            kind: "air".into(),
            ident: ident.into(),
            typ: Some("C17".into()),
            desc: None,
            role: "TPT".into(),
            country: Some("US".into()),
            notable: None,
            emergency: None,
            first,
            last: first + 600.0,
            min_nm: min,
            min_brg: 0.0,
            min_alt: None,
            max_alt: None,
        }
    }

    #[test]
    fn counts_and_prefixes() {
        let now = 2_000_000.0;
        let v = vec![s("a", "RCH871", now - 3600.0, 40.0), s("b", "RCH12", now - 90000.0, 12.0), s("c", "C", now - 7200.0, 80.0)];
        let st = compute(&v, now);
        assert_eq!((st.total, st.unique, st.last_day), (3, 3, 2));
        assert_eq!(st.callsigns, vec![("RCH".to_string(), 2)]);
        assert_eq!(st.closest.unwrap().ident, "RCH12");
        assert_eq!(st.by_hour.iter().sum::<usize>(), 3);
        assert_eq!(callsign_prefix(&s("ae01", "AE01", 0.0, 0.0)), None, "a bare hex isn't a callsign");
    }

    #[test]
    fn bar_chart_scales() {
        let rows = bars(&[0, 4, 8], 2);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].chars().collect::<Vec<_>>(), vec![' ', '█', '█']);
        assert_eq!(rows[0].chars().collect::<Vec<_>>(), vec![' ', ' ', '█']);
    }
}
