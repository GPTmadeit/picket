//! Settings, kept in ~/.config/picket/config.toml (or $PICKET_CONFIG_DIR). Your location and
//! your aisstream.io key are stored only there, on this machine, readable only by you.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Home {
    pub lat: f64,
    pub lon: f64,
    /// A short place name for the header ("Denver, CO"), never the street address.
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Layers {
    pub coast: bool,
    pub borders: bool,
    pub states: bool,
    pub cities: bool,
    pub bases: bool,
    pub rings: bool,
    pub trails: bool,
    pub vectors: bool,
    pub aircraft: bool,
    pub ships: bool,
    /// US military installations, as bare icons.
    pub installations: bool,
    /// Civilian drones heard over Remote ID, and their operators.
    pub drones: bool,
}

impl Default for Layers {
    fn default() -> Self {
        Layers { coast: true, borders: true, states: true, cities: true, bases: true, rings: true, trails: true, vectors: true, aircraft: true, ships: true, installations: true, drones: true }
    }
}

/// Your own receivers. Each is a URL; see the README for what each kind of receiver sends.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Sdr {
    /// ADS-B: "http://127.0.0.1:8080/data/aircraft.json" (readsb, dump1090-fa, tar1090) or
    /// "sbs://127.0.0.1:30003" (anything with BaseStation output).
    pub adsb: Vec<String>,
    /// AIS as NMEA: "udp://0.0.0.0:10110" (AIS-catcher, rtl_ais), "tcp://host:port" or
    /// "serial:///dev/ttyUSB0@38400".
    pub ais: Vec<String>,
    /// Drone Remote ID: "ble" (this computer's Bluetooth, Linux), "serial:///dev/ttyACM0" (an
    /// ESP32 receiver), "udp://0.0.0.0:4242" (JSON or hex lines), "cot://239.2.3.1:6969" (DragonSync / TAK).
    pub remote_id: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub home: Option<Home>,
    /// Radius of the scope in nautical miles.
    pub range_nm: f64,
    /// "auto" (your Omarchy theme if there is one, else phosphor), "omarchy", or a built-in.
    pub theme: String,
    pub sweep: bool,
    pub sweep_seconds: f64,
    /// "full", "brief" or "off".
    pub labels: String,
    pub layers: Layers,
    /// Draw the map and traffic past the round scope, out to the edges of the window.
    pub open_scope: bool,
    /// Announce traffic that comes this close to home. 0 turns it off.
    pub alert_radius_nm: f64,
    pub bell: bool,
    pub poll_seconds: f64,
    pub fps: u32,
    pub feeds: Vec<String>,
    /// Where ships come from: "aisstream" (worldwide, needs a free key) and "digitraffic"
    /// (the northern Baltic, no key).
    pub ship_feeds: Vec<String>,
    /// Your free key from aisstream.io. PICKET_AISSTREAM_KEY overrides it.
    pub aisstream_key: Option<String>,
    /// "view": aisstream is sent a box of whole 10-degree squares around what you're looking at.
    /// "world": it's asked for everything (more data, says nothing about where you look).
    pub ais_area: String,
    /// Width / height of one terminal cell, if your terminal doesn't report its pixel size.
    pub cell_aspect: Option<f64>,
    /// Hide coordinates and the place name, for screenshots.
    pub mask_position: bool,
    pub check_updates: bool,
    pub intro: bool,
    /// Military traffic that comes this close to home goes in the sightings log. 0 turns it off.
    pub log_radius_nm: f64,
    /// Announce rare and strategic aircraft (E-4B, B-2, Air Force One…) when they come into view.
    pub notable_alerts: bool,
    /// `picket watch`: desktop notifications as well as printed lines.
    pub notify: bool,
    /// Wide views shade the night side of the map and draw the day/night line.
    pub daynight: bool,
    /// Ripples, lock-on brackets, lost-contact ghosts and blip bloom.
    pub effects: bool,
    /// Land filled with a faint tint, like a chart.
    pub land_fill: bool,
    /// The scope face: lit from the centre, with faint scanlines.
    pub crt: bool,
    /// Trails coloured by altitude.
    pub alt_colors: bool,
    pub sdr: Sdr,
    /// Contacts to watch for anywhere in the world: an address, callsign, registration, MMSI,
    /// ship name or drone serial, with * as a wildcard ("ae04c5", "RCH*", "*KUZNETSOV*").
    pub watchlist: Vec<String>,
    /// Send what's on the scope to TAK as Cursor on Target: "udp://239.2.3.1:6969" (the ATAK
    /// SA multicast group) or a unicast "udp://host:port". Stays on your network.
    pub cot_out: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            home: None,
            range_nm: 100.0,
            theme: "auto".into(),
            sweep: true,
            sweep_seconds: 4.0,
            labels: "full".into(),
            layers: Layers::default(),
            open_scope: false,
            alert_radius_nm: 25.0,
            bell: false,
            poll_seconds: 5.0,
            fps: 20,
            feeds: vec!["adsb.fi".into(), "adsb.lol".into()],
            ship_feeds: vec!["aisstream".into(), "digitraffic".into()],
            aisstream_key: None,
            ais_area: "view".into(),
            cell_aspect: None,
            mask_position: false,
            check_updates: true,
            intro: true,
            log_radius_nm: 150.0,
            notable_alerts: true,
            notify: true,
            daynight: true,
            effects: true,
            land_fill: true,
            crt: true,
            alt_colors: true,
            sdr: Sdr::default(),
            watchlist: vec![],
            cot_out: None,
        }
    }
}

pub fn dir() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("PICKET_CONFIG_DIR") {
        return Some(PathBuf::from(d));
    }
    dirs::config_dir().map(|d| d.join("picket"))
}

pub fn path() -> Option<PathBuf> {
    dir().map(|d| d.join("config.toml"))
}

impl Config {
    pub fn load() -> Result<Config> {
        let Some(p) = path() else { return Ok(Config::default()) };
        match std::fs::read_to_string(&p) {
            Ok(s) => {
                let mut c: Config = toml::from_str(&s).with_context(|| format!("reading {}", p.display()))?;
                c.sanitize();
                Ok(c)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(e).with_context(|| format!("reading {}", p.display())),
        }
    }

    pub fn save(&self) -> Result<()> {
        let p = path().context("no config directory")?;
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        let text = format!("# picket settings. Delete this file to start over.\n\n{}", toml::to_string_pretty(self)?);
        let tmp = p.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        // It can hold an API key and your position: yours to read, nobody else's.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        std::fs::rename(&tmp, &p)?;
        Ok(())
    }

    /// The aisstream key to use: the environment's, else the saved one.
    pub fn ais_key(&self) -> Option<String> {
        std::env::var("PICKET_AISSTREAM_KEY").ok().or_else(|| self.aisstream_key.clone()).map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
    }

    pub fn sanitize(&mut self) {
        let fix = |v: f64, lo: f64, hi: f64, d: f64| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.range_nm = fix(self.range_nm, 1.0, 6000.0, 100.0);
        self.sweep_seconds = fix(self.sweep_seconds, 1.0, 30.0, 4.0);
        self.poll_seconds = fix(self.poll_seconds, 2.0, 300.0, 5.0);
        self.alert_radius_nm = fix(self.alert_radius_nm, 0.0, 1000.0, 25.0);
        self.log_radius_nm = fix(self.log_radius_nm, 0.0, 6000.0, 150.0);
        self.fps = self.fps.clamp(4, 60);
        if let Some(a) = self.cell_aspect
            && !(a.is_finite() && (0.2..=2.0).contains(&a))
        {
            self.cell_aspect = None;
        }
        if let Some(h) = &self.home
            && !(h.lat.is_finite() && h.lon.is_finite() && h.lat.abs() <= 90.0 && h.lon.abs() <= 180.0)
        {
            self.home = None;
        }
        if !matches!(self.labels.as_str(), "full" | "brief" | "off") {
            self.labels = "full".into();
        }
        if !matches!(self.ais_area.as_str(), "view" | "world") {
            self.ais_area = "view".into();
        }
        if self.cot_out.as_deref().is_some_and(|k| k.trim().is_empty()) {
            self.cot_out = None;
        }
        self.watchlist.retain(|w| !w.trim().is_empty());
        if self.aisstream_key.as_deref().is_some_and(|k| k.trim().is_empty()) {
            self.aisstream_key = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_files_fill_in_defaults() {
        let c: Config = toml::from_str("range_nm = 50\n[layers]\nstates = false\n").unwrap();
        assert_eq!(c.range_nm, 50.0);
        assert!(!c.layers.states);
        assert!(c.layers.borders, "unnamed layers keep their default");
        assert!(c.layers.ships && c.layers.aircraft);
        assert_eq!(c.theme, "auto");
        assert_eq!(c.ship_feeds, vec!["aisstream", "digitraffic"], "older files get the ship feeds");
        assert_eq!(c.aisstream_key, None);
    }

    #[test]
    fn nonsense_values_are_reined_in() {
        let mut c: Config = toml::from_str("range_nm = 0.0001\nfps = 900\nlabels = \"loud\"\ncell_aspect = 9.0\n[home]\nlat = 120.0\nlon = 0.0\nlabel = \"x\"\n").unwrap();
        c.sanitize();
        assert_eq!(c.range_nm, 1.0);
        assert_eq!(c.fps, 60);
        assert_eq!(c.labels, "full");
        assert_eq!(c.cell_aspect, None);
        assert_eq!(c.home, None);
    }

    #[test]
    fn round_trips() {
        let mut c = Config::default();
        c.home = Some(Home { lat: 1.5, lon: -2.25, label: "Somewhere".into() });
        c.aisstream_key = Some("abc123".into());
        let back: Config = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
