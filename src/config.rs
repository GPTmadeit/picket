//! Settings, kept in ~/.config/picket/config.toml (or $PICKET_CONFIG_DIR). Your location is
//! stored only there, on this machine.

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
}

impl Default for Layers {
    fn default() -> Self {
        Layers { coast: true, borders: true, states: true, cities: true, bases: true, rings: true, trails: true, vectors: true }
    }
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
    /// Width / height of one terminal cell, if your terminal doesn't report its pixel size.
    pub cell_aspect: Option<f64>,
    /// Hide coordinates and the place name, for screenshots.
    pub mask_position: bool,
    pub check_updates: bool,
    pub intro: bool,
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
            cell_aspect: None,
            mask_position: false,
            check_updates: true,
            intro: true,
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
        std::fs::rename(&tmp, &p)?;
        Ok(())
    }

    pub fn sanitize(&mut self) {
        let fix = |v: f64, lo: f64, hi: f64, d: f64| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.range_nm = fix(self.range_nm, 1.0, 6000.0, 100.0);
        self.sweep_seconds = fix(self.sweep_seconds, 1.0, 30.0, 4.0);
        self.poll_seconds = fix(self.poll_seconds, 2.0, 300.0, 5.0);
        self.alert_radius_nm = fix(self.alert_radius_nm, 0.0, 1000.0, 25.0);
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
        assert_eq!(c.theme, "auto");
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
        let back: Config = toml::from_str(&toml::to_string_pretty(&c).unwrap()).unwrap();
        assert_eq!(back, c);
    }
}
