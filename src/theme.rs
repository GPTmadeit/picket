//! Colour. Built-in phosphor palettes, plus `omarchy`, which is derived from the desktop's
//! current Omarchy theme and follows it live when the theme changes.

use ratatui::style::Color;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

static TRUECOLOR: AtomicBool = AtomicBool::new(true);

pub fn detect_truecolor() {
    let ct = std::env::var("COLORTERM").unwrap_or_default().to_ascii_lowercase();
    let term = std::env::var("TERM").unwrap_or_default();
    let yes = ct.contains("truecolor") || ct.contains("24bit") || term.contains("direct") || std::env::var_os("WT_SESSION").is_some();
    // Assume true colour unless the terminal plainly says it's an old one.
    let old = term == "linux" || term.starts_with("vt") || (term.contains("256color") && !yes && std::env::var_os("TMUX").is_some());
    TRUECOLOR.store(yes || !old, Ordering::Relaxed);
}

/// Whether the terminal shows 24-bit colour (the subtle tints need it).
pub fn truecolor() -> bool {
    TRUECOLOR.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub fn mix(self, o: Rgb, t: f32) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Rgb(m(self.0, o.0), m(self.1, o.1), m(self.2, o.2))
    }

    pub fn parse(s: &str) -> Option<Rgb> {
        let h = s.trim().trim_start_matches('#');
        if h.len() < 6 || !h.is_char_boundary(6) {
            return None;
        }
        let v = u32::from_str_radix(&h[..6], 16).ok()?;
        Some(Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
    }

    pub fn luma(self) -> f32 {
        0.2126 * self.0 as f32 + 0.7152 * self.1 as f32 + 0.0722 * self.2 as f32
    }

    pub fn color(self) -> Color {
        if TRUECOLOR.load(Ordering::Relaxed) { Color::Rgb(self.0, self.1, self.2) } else { Color::Indexed(xterm256(self)) }
    }
}

fn xterm256(c: Rgb) -> u8 {
    let level = |v: u8| -> usize { if v < 48 { 0 } else if v < 115 { 1 } else { ((v as usize - 35) / 40).min(5) } };
    let steps = [0u8, 95, 135, 175, 215, 255];
    let (r, g, b) = (level(c.0), level(c.1), level(c.2));
    let cube = Rgb(steps[r], steps[g], steps[b]);
    let avg = (c.0 as u32 + c.1 as u32 + c.2 as u32) / 3;
    let gi = if avg > 238 { 23 } else { (avg.saturating_sub(3)) / 10 };
    let gray = Rgb((8 + gi * 10) as u8, (8 + gi * 10) as u8, (8 + gi * 10) as u8);
    let d = |a: Rgb| (a.0 as i32 - c.0 as i32).pow(2) + (a.1 as i32 - c.1 as i32).pow(2) + (a.2 as i32 - c.2 as i32).pow(2);
    if d(gray) < d(cube) { 232 + gi as u8 } else { (16 + 36 * r + 6 * g + b) as u8 }
}

/// Every colour the scope and panels use, by role.
#[derive(Clone, Debug)]
pub struct Palette {
    pub name: String,
    /// The background the glow fades out to (cells themselves keep the terminal's own background).
    pub bg: Rgb,
    pub text: Rgb,
    pub text_dim: Rgb,
    pub text_hi: Rgb,
    pub accent: Rgb,
    pub bezel: Rgb,
    pub ring: Rgb,
    pub coast: Rgb,
    pub border: Rgb,
    pub state: Rgb,
    pub city: Rgb,
    pub base: Rgb,
    pub beam: Rgb,
    pub glow: Rgb,
    pub blip_hot: Rgb,
    pub blip: Rgb,
    pub blip_cold: Rgb,
    pub trail: Rgb,
    pub vector: Rgb,
    pub label: Rgb,
    pub alert: Rgb,
    pub warn: Rgb,
    pub info: Rgb,
    pub select_bg: Rgb,
    pub panel: Rgb,
}

struct Seed {
    bg: Rgb,
    fg: Rgb,
    hi: Rgb,
    accent: Rgb,
    alert: Rgb,
    warn: Rgb,
    info: Rgb,
    select_bg: Option<Rgb>,
}

fn derive(name: &str, s: Seed) -> Palette {
    let Seed { bg, fg, hi, accent, alert, warn, info, select_bg } = s;
    Palette {
        name: name.to_string(),
        bg,
        text: fg,
        text_dim: bg.mix(fg, 0.58),
        text_hi: hi,
        accent,
        bezel: bg.mix(accent, 0.62),
        ring: bg.mix(accent, 0.34),
        coast: bg.mix(fg, 0.62),
        border: bg.mix(fg, 0.80),
        state: bg.mix(fg, 0.40),
        city: bg.mix(fg, 0.55),
        base: bg.mix(info, 0.80),
        beam: accent.mix(hi, 0.45),
        glow: bg.mix(accent, 0.55),
        blip_hot: hi,
        blip: accent,
        blip_cold: bg.mix(accent, 0.58),
        trail: bg.mix(accent, 0.48),
        vector: bg.mix(accent, 0.72),
        label: fg.mix(hi, 0.35),
        alert,
        warn,
        info,
        select_bg: select_bg.unwrap_or_else(|| bg.mix(accent, 0.22)),
        panel: bg.mix(accent, 0.45),
    }
}

pub const BUILTIN: [&str; 4] = ["phosphor", "amber", "sonar", "nightops"];

pub fn builtin(name: &str) -> Option<Palette> {
    let s = match name {
        "phosphor" => Seed {
            bg: Rgb(2, 8, 4),
            fg: Rgb(110, 230, 140),
            hi: Rgb(225, 255, 230),
            accent: Rgb(51, 255, 102),
            alert: Rgb(255, 90, 80),
            warn: Rgb(240, 230, 90),
            info: Rgb(90, 220, 255),
            select_bg: None,
        },
        "amber" => Seed {
            bg: Rgb(10, 6, 1),
            fg: Rgb(255, 190, 90),
            hi: Rgb(255, 240, 205),
            accent: Rgb(255, 176, 0),
            alert: Rgb(255, 80, 60),
            warn: Rgb(255, 240, 120),
            info: Rgb(130, 210, 255),
            select_bg: None,
        },
        "sonar" => Seed {
            bg: Rgb(1, 6, 12),
            fg: Rgb(120, 205, 235),
            hi: Rgb(225, 248, 255),
            accent: Rgb(0, 210, 255),
            alert: Rgb(255, 95, 110),
            warn: Rgb(255, 215, 100),
            info: Rgb(150, 255, 210),
            select_bg: None,
        },
        // Red on black keeps night vision, like a darkened ops room.
        "nightops" => Seed {
            bg: Rgb(8, 1, 1),
            fg: Rgb(220, 70, 55),
            hi: Rgb(255, 170, 150),
            accent: Rgb(255, 40, 30),
            alert: Rgb(255, 230, 120),
            warn: Rgb(255, 150, 60),
            info: Rgb(255, 110, 140),
            select_bg: None,
        },
        _ => return None,
    };
    Some(derive(name, s))
}

/// Where Omarchy keeps the current theme's colours (new location first, then the old one).
pub fn omarchy_colors_path() -> Option<PathBuf> {
    let home = dirs::home_dir()?;
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/state"));
    [state.join("omarchy/current/theme/colors.toml"), home.join(".config/omarchy/current/theme/colors.toml")].into_iter().find(|p| p.is_file())
}

pub fn omarchy_theme_name() -> Option<String> {
    let home = dirs::home_dir()?;
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/state"));
    let n = std::fs::read_to_string(state.join("omarchy/current/theme.name")).ok()?;
    let n = n.trim().to_string();
    (!n.is_empty()).then_some(n)
}

pub fn omarchy_from_str(toml_text: &str, name: &str) -> Option<Palette> {
    let t: toml::Table = toml::from_str(toml_text).ok()?;
    let get = |k: &str| t.get(k).and_then(|v| v.as_str()).and_then(Rgb::parse);
    let bg = get("background")?;
    let fg = get("foreground")?;
    let accent = get("accent").or(get("green")).unwrap_or(fg);
    let light = t.get("mode").and_then(|v| v.as_str()) == Some("light") || bg.luma() > 140.0;
    let hi = if light { get("dark_foreground").map(|d| d.mix(Rgb(0, 0, 0), 0.5)).unwrap_or(Rgb(0, 0, 0)) } else { get("bright_foreground").unwrap_or(Rgb(255, 255, 255)) };
    let mut p = derive(
        name,
        Seed {
            bg,
            fg,
            hi,
            accent,
            alert: get("red").unwrap_or(Rgb(255, 80, 80)),
            warn: get("yellow").unwrap_or(Rgb(240, 220, 90)),
            info: get("cyan").or(get("blue")).unwrap_or(Rgb(90, 200, 255)),
            select_bg: get("selection"),
        },
    );
    if let Some(m) = get("muted") {
        p.text_dim = m.mix(fg, 0.25);
    }
    if light {
        // On a light background the glow has to darken, and the sweep needs more contrast.
        p.glow = bg.mix(accent, 0.35);
        p.ring = bg.mix(accent, 0.45);
        p.state = bg.mix(fg, 0.45);
    }
    Some(p)
}

pub struct OmarchyWatch {
    pub path: PathBuf,
    pub mtime: Option<SystemTime>,
}

impl OmarchyWatch {
    pub fn load() -> Option<(Palette, OmarchyWatch)> {
        let path = omarchy_colors_path()?;
        let text = std::fs::read_to_string(&path).ok()?;
        let name = format!("omarchy:{}", omarchy_theme_name().unwrap_or_else(|| "current".into()).to_lowercase());
        let p = omarchy_from_str(&text, &name)?;
        let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
        Some((p, OmarchyWatch { path, mtime }))
    }

    /// Re-reads the theme if Omarchy has switched it since the last look.
    pub fn changed(&self) -> bool {
        let now = omarchy_colors_path();
        if now.as_ref() != Some(&self.path) {
            return true;
        }
        std::fs::metadata(&self.path).and_then(|m| m.modified()).ok() != self.mtime
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MATRIX: &str = r##"
mode = "dark"
accent = "#00FF41"
selection = "#003B00"
muted = "#2F7A43"
background = "#020A04"
foreground = "#00E639"
dark_foreground = "#008F11"
bright_foreground = "#D4FFDC"
red = "#E6FF00"
yellow = "#A8FF60"
cyan = "#00FFD0"
"##;

    #[test]
    fn omarchy_colours_become_a_palette() {
        let p = omarchy_from_str(MATRIX, "omarchy:matrix").unwrap();
        assert_eq!(p.bg, Rgb(2, 10, 4));
        assert_eq!(p.accent, Rgb(0, 255, 65));
        assert_eq!(p.blip_hot, Rgb(0xD4, 0xFF, 0xDC));
        assert_eq!(p.alert, Rgb(0xE6, 0xFF, 0x00));
        assert_eq!(p.select_bg, Rgb(0, 0x3B, 0));
        // Map lines sit between the background and the text.
        assert!(p.state.luma() > p.bg.luma() && p.state.luma() < p.border.luma());
    }

    #[test]
    fn light_themes_still_contrast() {
        let t = "mode = \"light\"\nbackground = \"#eff1f5\"\nforeground = \"#4c4f69\"\naccent = \"#1e66f5\"\ndark_foreground = \"#9ca0b0\"";
        let p = omarchy_from_str(t, "x").unwrap();
        assert!(p.blip_hot.luma() < p.bg.luma(), "hot blips are dark on a light background");
    }

    #[test]
    fn a_theme_without_the_basics_is_refused() {
        assert!(omarchy_from_str("accent = \"#00ff00\"", "x").is_none());
        assert!(omarchy_from_str("not toml", "x").is_none());
    }

    #[test]
    fn builtins_exist() {
        for n in BUILTIN {
            assert!(builtin(n).is_some(), "{n}");
        }
        assert!(builtin("nope").is_none());
    }

    #[test]
    fn hex_and_mixing() {
        assert_eq!(Rgb::parse("#ff8000"), Some(Rgb(255, 128, 0)));
        assert_eq!(Rgb::parse("00ff41ee"), Some(Rgb(0, 255, 65)));
        assert_eq!(Rgb::parse("#fff"), None);
        assert_eq!(Rgb(0, 0, 0).mix(Rgb(200, 100, 50), 0.5), Rgb(100, 50, 25));
    }

    #[test]
    fn xterm_fallback_picks_close_colours() {
        assert_eq!(xterm256(Rgb(0, 0, 0)), 16);
        assert_eq!(xterm256(Rgb(255, 255, 255)), 231);
        assert_eq!(xterm256(Rgb(0, 255, 0)), 46);
        assert_eq!(xterm256(Rgb(128, 128, 128)), 244);
    }
}
