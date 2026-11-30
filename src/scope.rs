//! The scope: a plan position indicator drawn in braille dots (2x4 per cell), with a rotating
//! sweep and phosphor afterglow, a map overlay, range rings, a bearing scale, and data-tagged
//! targets that light up as the beam passes them.

use crate::app::{App, LabelMode};
use crate::geo::{self, GeoBox, Projection};
use crate::mapdata::{Kind, PlaceKind};
use crate::theme::{Palette, Rgb};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use std::f64::consts::TAU;

const BRAILLE: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
/// Degrees behind the beam over which the afterglow falls to 1/e.
const GLOW_TAU: f32 = 22.0;
const GLOW_LEVELS: f32 = 16.0;

#[derive(Clone, Default)]
pub struct Dots {
    w: usize,
    h: usize,
    pub bits: Vec<u8>,
}

impl Dots {
    fn reset(&mut self, w: usize, h: usize) {
        self.w = w;
        self.h = h;
        self.bits.clear();
        self.bits.resize(w * h, 0);
    }

    /// The cell a dot falls in, if it's on the canvas.
    #[inline]
    fn cell(&self, x: f64, y: f64) -> Option<usize> {
        if !(x >= 0.0 && y >= 0.0) {
            return None;
        }
        let (px, py) = (x as usize, y as usize);
        (px < self.w * 2 && py < self.h * 4).then(|| (py >> 2) * self.w + (px >> 1))
    }

    #[inline]
    fn set(&mut self, x: f64, y: f64) {
        if !(x >= 0.0 && y >= 0.0) {
            return;
        }
        let (px, py) = (x as usize, y as usize);
        if px >= self.w * 2 || py >= self.h * 4 {
            return;
        }
        self.bits[(py >> 2) * self.w + (px >> 1)] |= BRAILLE[py & 3][px & 1];
    }
}

/// Where the scope sits in dot ("pixel") space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geom {
    pub w: u16,
    pub h: u16,
    pub pw: f64,
    pub ph: f64,
    pub cx: f64,
    pub cy: f64,
    /// Radius of the range circle in dots, horizontally and vertically.
    pub rx: f64,
    pub ry: f64,
    pub range_nm: f64,
    /// Physical width / height of one dot.
    pub aspect: f64,
    pub open: bool,
}

impl Geom {
    pub fn new(w: u16, h: u16, aspect: f64, range_nm: f64, open: bool) -> Geom {
        let (pw, ph) = (w as f64 * 2.0, h as f64 * 4.0);
        // Leave room outside the circle for the bearing numbers.
        let (mx, my) = (10.0f64.min(pw * 0.12), 5.0f64.min(ph * 0.1));
        let avail_w = (pw - 2.0 * mx).max(4.0) * aspect;
        let avail_h = (ph - 2.0 * my).max(4.0);
        let r = (avail_w.min(avail_h) / 2.0).max(2.0);
        Geom { w, h, pw, ph, cx: pw / 2.0, cy: ph / 2.0, rx: r / aspect, ry: r, range_nm, aspect, open }
    }
    pub fn sx(&self) -> f64 {
        self.rx / self.range_nm
    }
    pub fn sy(&self) -> f64 {
        self.ry / self.range_nm
    }
    pub fn px(&self, east: f64, north: f64) -> (f64, f64) {
        (self.cx + east * self.sx(), self.cy - north * self.sy())
    }
    /// Distance from the centre as a fraction of the range circle.
    pub fn rnorm(&self, x: f64, y: f64) -> f64 {
        (((x - self.cx) / self.rx).powi(2) + ((y - self.cy) / self.ry).powi(2)).sqrt()
    }
    pub fn on_canvas(&self, x: f64, y: f64) -> bool {
        x >= 0.0 && y >= 0.0 && x < self.pw && y < self.ph
    }
    pub fn visible(&self, x: f64, y: f64) -> bool {
        self.on_canvas(x, y) && (self.open || self.rnorm(x, y) <= 1.0)
    }
    /// Nautical miles per dot (vertically).
    pub fn nm_per_px(&self) -> f64 {
        self.range_nm / self.ry
    }
    /// How far from the centre anything on screen can be.
    pub fn reach_nm(&self) -> f64 {
        if self.open { (self.cx / self.sx()).hypot(self.cy / self.sy()) } else { self.range_nm }
    }
}

#[derive(Clone, Copy)]
struct Pat {
    mask: u32,
    period: u32,
}

const SOLID: Pat = Pat { mask: 1, period: 1 };
const DASHED: Pat = Pat { mask: 0b0111, period: 5 };
const DOTTED: Pat = Pat { mask: 1, period: 2 };
const SPARSE: Pat = Pat { mask: 1, period: 5 };

impl Pat {
    #[inline]
    fn on(self, c: u32) -> bool {
        (self.mask >> (c % self.period)) & 1 == 1
    }
}

/// Draws a segment, clipped to the canvas (and to the circle unless `circle` is false).
fn line(d: &mut Dots, g: &Geom, a: (f64, f64), b: (f64, f64), pat: Pat, ctr: &mut u32, circle: bool) {
    let (x0, y0) = a;
    let (dx, dy) = (b.0 - x0, b.1 - y0);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, x0), (dx, g.pw - 1e-6 - x0), (-dy, y0), (dy, g.ph - 1e-6 - y0)] {
        if p == 0.0 {
            if q < 0.0 {
                return;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return;
                }
                t0 = t0.max(r);
            } else {
                if r < t0 {
                    return;
                }
                t1 = t1.min(r);
            }
        }
    }
    let (ax, ay, bx, by) = (x0 + t0 * dx, y0 + t0 * dy, x0 + t1 * dx, y0 + t1 * dy);
    let steps = (bx - ax).abs().max((by - ay).abs()).ceil().max(1.0) as u32;
    let clip = circle && !g.open;
    for i in 0..=steps {
        *ctr = ctr.wrapping_add(1);
        if !pat.on(*ctr) {
            continue;
        }
        let t = i as f64 / steps as f64;
        let (x, y) = (ax + (bx - ax) * t, ay + (by - ay) * t);
        if clip && g.rnorm(x, y) > 1.0 {
            continue;
        }
        d.set(x, y);
    }
}

fn raster(d: &mut Dots, g: &Geom, proj: &Projection, layer: &crate::mapdata::Layer, bbox: &GeoBox, pat: Pat, max_zoom10: u8) {
    let max_seg = (g.pw + g.ph) * 1.5;
    for ch in &layer.chunks {
        if ch.min_zoom > max_zoom10 || !bbox.intersects(ch.min_lat as f64, ch.max_lat as f64, ch.min_lon as f64, ch.max_lon as f64) {
            continue;
        }
        let mut prev: Option<(f64, f64)> = None;
        let mut ctr = 0u32;
        for p in layer.points(ch) {
            let cur = proj.forward(p[0] as f64, p[1] as f64).map(|(e, n)| g.px(e, n));
            if let (Some(a), Some(b)) = (prev, cur)
                && (b.0 - a.0).abs() + (b.1 - a.1).abs() < max_seg
            {
                line(d, g, a, b, pat, &mut ctr, true);
            }
            prev = cur;
        }
    }
}

fn ellipse(d: &mut Dots, g: &Geom, r_nm: f64, pat: Pat, density: f64, clip: bool) {
    let (rx, ry) = (r_nm * g.sx(), r_nm * g.sy());
    let n = (TAU * rx.max(ry) * density).ceil().max(12.0) as u32;
    for i in 0..n {
        if !pat.on(i) {
            continue;
        }
        let t = i as f64 / n as f64 * TAU;
        let (x, y) = (g.cx + rx * t.sin(), g.cy - ry * t.cos());
        if clip && !g.open && g.rnorm(x, y) > 1.0 + 1e-6 {
            continue;
        }
        d.set(x, y);
    }
}

/// The web-map zoom level showing about as much ground per pixel as one dot on the scope.
pub fn map_zoom(nm_per_dot: f64) -> f64 {
    (156_543.0 / (nm_per_dot * 1852.0)).log2()
}

/// A round number of miles that gives three to five rings.
pub fn ring_step(range: f64) -> f64 {
    let raw = range / 4.0;
    let mag = 10f64.powf(raw.log10().floor());
    let n = raw / mag;
    let nice = if n < 1.5 {
        1.0
    } else if n < 2.25 {
        2.0
    } else if n < 3.5 {
        2.5
    } else if n < 7.5 {
        5.0
    } else {
        10.0
    };
    nice * mag
}

/// Velocity leaders show where a target will be in this many minutes.
pub fn vector_minutes(range: f64) -> f64 {
    match range {
        r if r <= 15.0 => 1.0,
        r if r <= 60.0 => 2.0,
        r if r <= 200.0 => 5.0,
        r if r <= 800.0 => 10.0,
        _ => 20.0,
    }
}

pub fn fmt_nm(v: f64) -> String {
    if v < 10.0 && v.fract().abs() > 1e-9 { format!("{v:.1}") } else { format!("{v:.0}") }
}

#[derive(Clone, Copy, PartialEq)]
struct Key {
    geom: [u64; 6],
    center: [u64; 2],
    layers: u16,
}

/// Fills land into `cov`: per cell, how many of its four sample points (2x2) are on land.
/// Each tile ring is filled even-odd by scanline, and the rings XOR together, so tiles that
/// leave the view, holes and islands all come out right.
fn fill_land(cov: &mut Vec<u8>, g: &Geom, proj: &Projection, layer: &crate::mapdata::Layer, bbox: &GeoBox) {
    let (w, h) = (g.w as usize, g.h as usize);
    let (sw, sh) = (w * 2, h * 2);
    let mut bits = vec![false; sw * sh];
    let mut xs: Vec<(u32, f32)> = Vec::new();
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for ring in &layer.lines {
        if !bbox.intersects(ring.min_lat as f64, ring.max_lat as f64, ring.min_lon as f64, ring.max_lon as f64) {
            continue;
        }
        pts.clear();
        let mut ok = true;
        for p in layer.points(ring) {
            match proj.forward(p[0] as f64, p[1] as f64) {
                // Sample space: one column per dot, one row per two dots.
                Some((e, n)) => {
                    let (x, y) = g.px(e, n);
                    pts.push((x - 0.5, (y - 1.0) / 2.0));
                }
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok || pts.len() < 3 {
            continue;
        }
        xs.clear();
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            if a.1 == b.1 {
                continue;
            }
            let (lo, hi) = if a.1 < b.1 { (a.1, b.1) } else { (b.1, a.1) };
            let r0 = lo.ceil().max(0.0);
            let r1 = hi.ceil().min(sh as f64);
            let mut r = r0;
            while r < r1 {
                let x = a.0 + (r - a.1) * (b.0 - a.0) / (b.1 - a.1);
                xs.push((r as u32, x as f32));
                r += 1.0;
            }
        }
        xs.sort_unstable_by(|p, q| p.0.cmp(&q.0).then(p.1.total_cmp(&q.1)));
        for pair in xs.chunks(2) {
            let [(row, a), (row2, b)] = pair else { continue };
            if row != row2 {
                continue;
            }
            let c0 = (a.ceil().max(0.0)) as usize;
            let c1 = (b.ceil().max(0.0) as usize).min(sw);
            let base = *row as usize * sw;
            for c in c0..c1 {
                bits[base + c] ^= true;
            }
        }
    }
    cov.clear();
    cov.resize(w * h, 0);
    for row in 0..h {
        for col in 0..w {
            let (r0, c0) = (row * 2, col * 2);
            cov[row * w + col] = bits[r0 * sw + c0] as u8 + bits[r0 * sw + c0 + 1] as u8 + bits[(r0 + 1) * sw + c0] as u8 + bits[(r0 + 1) * sw + c0 + 1] as u8;
        }
    }
}

#[derive(Default)]
pub struct ScopeCache {
    key: Option<Key>,
    coast: Dots,
    border: Dots,
    state: Dots,
    ring: Dots,
    bezel: Dots,
    trail: Dots,
    vector: Dots,
    beam: Dots,
    /// Per cell, how much of it is land (0-4).
    land: Vec<u8>,
    /// Per cell, the altitude of the trail dot drawn there (for altitude colours).
    trail_alt: Vec<i32>,
    /// Per cell, blip bloom this frame: strength and colour.
    bloom: Vec<(f32, Rgb)>,
    /// Ripples from freshly painted contacts, the bearing line to the selected one, and the
    /// day/night line.
    ping: Dots,
    ping_hot: Dots,
    lead: Dots,
    term: Dots,
    /// Per cell, how far into night it is (0 day, 1 night); empty when not shading.
    night: Vec<f32>,
    sun_key: Option<[u64; 5]>,
    /// The track the brackets are locked on, and since when.
    lock: Option<(String, f64)>,
    cell_ang: Vec<f32>,
    cell_r: Vec<f32>,
    cell_key: Option<[u64; 4]>,
    pub geom: Option<Geom>,
    /// Screen cells of the blips drawn last frame, for mouse picking.
    pub hits: Vec<(u16, u16, String)>,
    pub vector_min: f64,
    pub detailed: bool,
}

impl ScopeCache {
    fn ensure_static(&mut self, g: &Geom, proj: &Projection, app: &App) {
        let l = &app.cfg.layers;
        let fill = l.coast && app.cfg.land_fill && crate::theme::truecolor();
        let bits = [l.coast, l.borders, l.states, l.rings, fill].iter().enumerate().fold(0u16, |acc, (i, on)| acc | ((*on as u16) << i));
        let key = Key {
            geom: [g.w as u64, g.h as u64, g.aspect.to_bits(), g.range_nm.to_bits(), g.open as u64, 0],
            center: [proj.center.lat.to_bits(), proj.center.lon.to_bits()],
            layers: bits,
        };
        if self.key == Some(key) {
            return;
        }
        self.key = Some(key);
        let (w, h) = (g.w as usize, g.h as usize);
        for d in [&mut self.coast, &mut self.border, &mut self.state, &mut self.ring, &mut self.bezel] {
            d.reset(w, h);
        }
        self.detailed = g.nm_per_px() < 1.1;
        let bbox = GeoBox::around(proj.center, g.reach_nm() * 1.05 + 1.0);
        let m = &app.map;
        // Finer boundaries (English counties, small lakes) only show once zoomed in far enough.
        let z = map_zoom(g.nm_per_px());
        let zoom10 = |extra: f64| ((z + extra) * 10.0).clamp(0.0, 255.0) as u8;
        if l.coast {
            raster(&mut self.coast, g, proj, m.layer(Kind::Coast, self.detailed), &bbox, SOLID, zoom10(3.0));
            raster(&mut self.coast, g, proj, m.layer(Kind::Lake, self.detailed), &bbox, SOLID, zoom10(1.0));
        }
        if fill {
            // The detailed land only close in; the overview is plenty for wide views.
            fill_land(&mut self.land, g, proj, m.layer(Kind::Land, self.detailed), &bbox);
        } else {
            self.land.clear();
        }
        if l.borders {
            raster(&mut self.border, g, proj, m.layer(Kind::Border, self.detailed), &bbox, SOLID, zoom10(3.0));
        }
        if l.states {
            raster(&mut self.state, g, proj, m.layer(Kind::State, self.detailed), &bbox, DASHED, zoom10(0.5));
        }
        // The bezel and its bearing scale are always there; the rest of the graticule is optional.
        ellipse(&mut self.bezel, g, g.range_nm, SOLID, 1.6, false);
        for deg in (0..360).step_by(5) {
            let len = if deg % 30 == 0 {
                0.05
            } else if deg % 10 == 0 {
                0.028
            } else {
                0.012
            };
            let (s, c) = (deg as f64).to_radians().sin_cos();
            let outer = (g.cx + g.rx * s, g.cy - g.ry * c);
            let inner = (g.cx + g.rx * (1.0 - len) * s, g.cy - g.ry * (1.0 - len) * c);
            line(&mut self.bezel, g, outer, inner, SOLID, &mut 0, false);
        }
        if l.rings {
            let step = ring_step(g.range_nm);
            let limit = g.reach_nm();
            let mut r = step;
            while r < limit - 1e-6 && r / step < 60.0 {
                if (r - g.range_nm).abs() > 1e-6 {
                    ellipse(&mut self.ring, g, r, DOTTED, 1.0, true);
                }
                r += step;
            }
            let reach_px = if g.open { g.pw.max(g.ph) * 2.0 } else { 1.0 };
            for deg in [0.0f64, 90.0, 180.0, 270.0] {
                let (s, c) = deg.to_radians().sin_cos();
                let a = (g.cx + g.rx * 0.04 * s, g.cy - g.ry * 0.04 * c);
                let f = if g.open { reach_px / g.rx.min(g.ry) } else { 0.97 };
                let b = (g.cx + g.rx * f * s, g.cy - g.ry * f * c);
                line(&mut self.ring, g, a, b, SPARSE, &mut 0, true);
            }
        }
    }

    /// The day/night line and the night side's shading, for wide views. Recomputed when the view
    /// changes or once a minute as the sun moves.
    fn ensure_sun(&mut self, g: &Geom, proj: &Projection, now: f64, on: bool) {
        if !on {
            if self.sun_key.is_some() {
                self.sun_key = None;
                self.night.clear();
                self.term.reset(g.w as usize, g.h as usize);
            }
            return;
        }
        let key = [g.w as u64 | (g.h as u64) << 16, g.range_nm.to_bits(), proj.center.lat.to_bits(), proj.center.lon.to_bits(), (now / 60.0).floor() as u64 ^ (g.open as u64) << 63];
        if self.sun_key == Some(key) {
            return;
        }
        self.sun_key = Some(key);
        let sun = geo::subsolar(now);
        let (w, h) = (g.w as usize, g.h as usize);
        self.term.reset(w, h);
        // The terminator is the great circle 90° from the subsolar point.
        let mut prev: Option<(f64, f64)> = None;
        let mut ctr = 0u32;
        for i in 0..=720 {
            let p = geo::destination(sun, i as f64 * 0.5, geo::EARTH_RADIUS_NM * std::f64::consts::FRAC_PI_2);
            let cur = proj.forward(p.lat, p.lon).map(|(e, n)| g.px(e, n));
            if let (Some(a), Some(b)) = (prev, cur)
                && (b.0 - a.0).abs() + (b.1 - a.1).abs() < (g.pw + g.ph) * 0.5
            {
                line(&mut self.term, g, a, b, DASHED, &mut ctr, true);
            }
            prev = cur;
        }
        self.night.clear();
        self.night.reserve(w * h);
        for row in 0..h {
            for col in 0..w {
                let (x, y) = (col as f64 * 2.0 + 1.0, row as f64 * 4.0 + 2.0);
                let ll = proj.inverse((x - g.cx) / g.sx(), (g.cy - y) / g.sy());
                // Civil twilight: fully dark once the sun is 6° down.
                let e = geo::sun_sin_elev(ll, sun);
                self.night.push(((0.0 - e) / 0.105).clamp(0.0, 1.0) as f32);
            }
        }
    }

    fn ensure_cells(&mut self, g: &Geom) {
        let key = [g.w as u64, g.h as u64, g.aspect.to_bits(), g.ry.to_bits()];
        if self.cell_key == Some(key) {
            return;
        }
        self.cell_key = Some(key);
        let n = g.w as usize * g.h as usize;
        self.cell_ang.clear();
        self.cell_r.clear();
        self.cell_ang.reserve(n);
        self.cell_r.reserve(n);
        for row in 0..g.h {
            for col in 0..g.w {
                let dx = (col as f64 * 2.0 + 1.0 - g.cx) * g.aspect;
                let dy = row as f64 * 4.0 + 2.0 - g.cy;
                self.cell_ang.push(geo::norm_deg(dx.atan2(-dy).to_degrees()) as f32);
                self.cell_r.push((dx.hypot(dy) / g.ry) as f32);
            }
        }
    }
}

/// How lit a cell is by the passing beam: 1 under it, fading behind it.
#[inline]
fn glow_at(sweep: f32, ang: f32, r: f32, open: bool) -> f32 {
    if r > 1.0 && !open {
        return 0.0;
    }
    let d = (sweep - ang).rem_euclid(360.0);
    if d > 200.0 {
        return 0.0;
    }
    let g = (-d / GLOW_TAU).exp();
    let g = if r > 1.0 { g * (1.0 - (r - 1.0) * 2.0).max(0.0) } else { g };
    // A few discrete levels: a cell only needs redrawing when it crosses one, which keeps the
    // terminal traffic (and CPU) low while the beam turns.
    (g * GLOW_LEVELS).floor() / GLOW_LEVELS
}

/// Low is warm, high is cool: the theme's warning colour at the ground, its blip colour in the
/// middle, its info colour at 40,000 ft and up.
fn alt_color(p: &Palette, alt: i32) -> Rgb {
    let t = (alt.max(0) as f32 / 40_000.0).min(1.0);
    if t < 0.5 { p.warn.mix(p.blip, t * 2.0) } else { p.blip.mix(p.info, (t - 0.5) * 2.0) }
}

fn blip_color(p: &Palette, b: f32) -> Rgb {
    if b > 0.72 { p.blip.mix(p.blip_hot, (b - 0.72) / 0.28) } else { p.blip_cold.mix(p.blip, ((b - 0.3) / 0.42).max(0.0)) }
}

/// Cells already holding text this frame.
struct Occ {
    w: i32,
    h: i32,
    used: Vec<bool>,
}

impl Occ {
    fn new(w: u16, h: u16) -> Occ {
        Occ { w: w as i32, h: h as i32, used: vec![false; w as usize * h as usize] }
    }
    fn free(&self, x: i32, y: i32, len: i32) -> bool {
        if y < 0 || y >= self.h || x < 0 || x + len > self.w {
            return false;
        }
        (x..x + len).all(|cx| !self.used[(y * self.w + cx) as usize])
    }
    fn mark(&mut self, x: i32, y: i32, len: i32) {
        if y < 0 || y >= self.h {
            return;
        }
        for cx in x.max(0)..(x + len).min(self.w) {
            self.used[(y * self.w + cx) as usize] = true;
        }
    }
}

/// Writes text into the scope, keeping each cell's background (so the glow shows through).
fn put(buf: &mut Buffer, area: Rect, x: i32, y: i32, s: &str, fg: Rgb, bold: bool) {
    if y < 0 || y >= area.height as i32 {
        return;
    }
    for (i, ch) in s.chars().enumerate() {
        let cx = x + i as i32;
        if cx < 0 || cx >= area.width as i32 {
            continue;
        }
        if let Some(c) = buf.cell_mut((area.x + cx as u16, area.y + y as u16)) {
            c.set_char(ch).set_fg(fg.color());
            if bold {
                c.modifier.insert(Modifier::BOLD);
            }
        }
    }
}

fn put_bg(buf: &mut Buffer, area: Rect, x: i32, y: i32, s: &str, fg: Rgb, bg: Rgb) {
    if y < 0 || y >= area.height as i32 {
        return;
    }
    for (i, ch) in s.chars().enumerate() {
        let cx = x + i as i32;
        if cx >= 0
            && cx < area.width as i32
            && let Some(c) = buf.cell_mut((area.x + cx as u16, area.y + y as u16))
        {
            c.set_char(ch).set_fg(fg.color()).set_bg(bg.color());
            c.modifier.insert(Modifier::BOLD);
        }
    }
}

struct Blip {
    hex: String,
    x: f64,
    y: f64,
    col: i32,
    row: i32,
    bright: f32,
    selected: bool,
    stale: bool,
    emergency: bool,
    notable: bool,
    sea: bool,
    drone: bool,
    sym: char,
    line1: String,
    line2: String,
}

/// Points along a bearing, for tracks just past the edge of the scope.
fn arrow(bearing: f64) -> &'static str {
    const A: [&str; 8] = ["↑", "↗", "→", "↘", "↓", "↙", "←", "↖"];
    A[((geo::norm_deg(bearing) + 22.5) / 45.0) as usize % 8]
}

fn alt_short(alt: Option<i32>, ground: bool) -> String {
    if ground {
        return "GND".into();
    }
    match alt {
        Some(a) => format!("{:03}", (a.max(0) + 50) / 100),
        None => "---".into(),
    }
}

fn trend(vrate: Option<i32>) -> char {
    match vrate {
        Some(v) if v > 400 => '↑',
        Some(v) if v < -400 => '↓',
        _ => ' ',
    }
}

pub fn draw(buf: &mut Buffer, area: Rect, app: &App, cache: &mut ScopeCache, now: f64) {
    if area.width < 12 || area.height < 6 {
        return;
    }
    let pal = &app.palette;
    let g = Geom::new(area.width, area.height, app.dot_aspect, app.range_shown, app.cfg.open_scope);
    let proj = Projection::new(app.center);
    cache.ensure_static(&g, &proj, app);
    cache.ensure_cells(&g);
    cache.geom = Some(g);
    cache.vector_min = vector_minutes(g.range_nm);
    let (w, h) = (g.w as usize, g.h as usize);
    cache.trail.reset(w, h);
    cache.vector.reset(w, h);
    cache.beam.reset(w, h);
    cache.ping.reset(w, h);
    cache.ping_hot.reset(w, h);
    cache.trail_alt.clear();
    cache.trail_alt.resize(w * h, i32::MIN);
    let rich = crate::theme::truecolor();
    cache.bloom.clear();
    cache.bloom.resize(w * h, (0.0, pal.bg));
    cache.lead.reset(w, h);
    let fx = app.cfg.effects;
    cache.ensure_sun(&g, &proj, now, app.cfg.daynight && g.reach_nm() >= 400.0);

    let l = &app.cfg.layers;
    let sweeping = app.cfg.sweep;
    let period = app.cfg.sweep_seconds;
    let sel = app.selected.as_deref();

    // Targets, with their history dots and velocity leaders.
    let mut blips: Vec<Blip> = Vec::new();
    // Drone operators (or take-off points): where, whose, and whether it's the take-off point.
    let mut operators: Vec<(f64, f64, String, bool)> = Vec::new();
    for v in &app.visible {
        let Some(t) = app.tracks.get(&v.hex) else { continue };
        // A replay moves too fast for the beam's paint to keep up: everything shows where it is.
        let (pos, bright) = if sweeping && app.replay.is_none() {
            match t.painted {
                Some(p) => (p.pos, ((-(now - p.t) / (period * 0.9)).exp() as f32).max(0.3)),
                None => continue,
            }
        } else {
            (v.pos, 0.82)
        };
        let Some((e, n)) = proj.forward(pos.lat, pos.lon) else { continue };
        let (x, y) = g.px(e, n);
        if !g.visible(x, y) {
            continue;
        }
        if l.trails {
            let mut last = (x, y);
            let mut dots = 0;
            for hp in t.hist.iter().rev() {
                if let Some((he, hn)) = proj.forward(hp.pos.lat, hp.pos.lon) {
                    let (hx, hy) = g.px(he, hn);
                    if ((hx - last.0) * g.aspect).hypot(hy - last.1) >= 3.0 && g.visible(hx, hy) {
                        cache.trail.set(hx, hy);
                        if let Some(i) = cache.trail.cell(hx, hy) {
                            cache.trail_alt[i] = if t.is_sea() { -1 } else { hp.alt.unwrap_or(i32::MIN) };
                        }
                        last = (hx, hy);
                        dots += 1;
                        if dots >= 10 {
                            break;
                        }
                    }
                }
            }
        }
        if l.vectors
            && let (Some(gs), Some(trk)) = (t.c.gs, t.c.track)
            && gs > t.moving_speed()
            && !t.on_ground()
            && !t.is_stale(now)
        {
            let end = geo::destination(pos, trk, gs * cache.vector_min / 60.0);
            if let Some((ve, vn)) = proj.forward(end.lat, end.lon) {
                line(&mut cache.vector, &g, (x, y), g.px(ve, vn), SOLID, &mut 0, true);
            }
        }
        // A ripple spreads from a contact as the beam paints it: new ones, rare ones and emergencies.
        let emergency = t.emergency().is_some();
        if fx
            && sweeping
            && let Some(p) = t.painted
            && (t.notable.is_some() || emergency || now - t.first_seen < 30.0)
        {
            let age = now - p.t;
            if (0.0..1.1).contains(&age) {
                let k = age / 1.1;
                let r = 2.0 + k * 9.0;
                let layer = if emergency { &mut cache.ping_hot } else { &mut cache.ping };
                let n = (TAU * r * 1.3).ceil() as u32;
                for i in 0..n {
                    // Thin the ring out as it fades.
                    if (i as f64 / n as f64) > 1.0 - k * 0.35 && i % 2 == 1 {
                        continue;
                    }
                    let a = i as f64 / n as f64 * TAU;
                    let (px, py) = (x + r / g.aspect * a.sin(), y - r * a.cos());
                    if g.visible(px, py) {
                        layer.set(px, py);
                    }
                }
            }
        }
        // The selected track gets a dotted bearing line from home.
        if fx
            && sel == Some(v.hex.as_str())
            && let Some((he, hn)) = proj.forward(app.home.lat, app.home.lon)
        {
            line(&mut cache.lead, &g, g.px(he, hn), (x, y), DOTTED, &mut 0, true);
        }
        // A drone's operator, joined to it by a dotted line.
        if let Some(d) = &t.c.drone
            && let Some(op) = d.op_pos
            && let Some((oe, on)) = proj.forward(op.lat, op.lon)
        {
            let (ox, oy) = g.px(oe, on);
            if g.visible(ox, oy) {
                line(&mut cache.lead, &g, (x, y), (ox, oy), DOTTED, &mut 0, true);
                operators.push((ox, oy, t.c.short_ident(), d.op_kind == 0));
            }
        }
        let ident: String = t.c.short_ident().chars().take(8).collect();
        let (line1, line2) = match app.labels {
            LabelMode::Full if t.is_drone() => (
                format!("{ident} UAS"),
                match t.c.drone.as_ref().and_then(|d| d.height_m) {
                    Some(h) => format!("{h:.0}M {}", t.c.gs.map(|g| format!("{:.0}KT", g)).unwrap_or_default()),
                    None => t.c.gs.map(|g| format!("{g:.0}KT")).unwrap_or_default(),
                },
            ),
            LabelMode::Full if t.is_sea() => (
                format!("{ident} {}", t.info.role.code()),
                match t.c.gs {
                    Some(v) if v >= 0.5 => format!("{v:.0}KT"),
                    _ => t.alt_column(),
                },
            ),
            LabelMode::Full => {
                let doing = app.doing.get(&v.hex).and_then(|d| d.tag()).map(|d| format!(" {d}")).unwrap_or_default();
                (format!("{ident} {}", t.type_label()), format!("{}{}{:>4}{doing}", alt_short(t.alt_ft(), t.on_ground()), trend(t.c.vrate), t.c.gs.map(|s| format!("{s:.0}")).unwrap_or_default()))
            }
            LabelMode::Brief => (ident, String::new()),
            LabelMode::Off => (String::new(), String::new()),
        };
        blips.push(Blip {
            hex: v.hex.clone(),
            x,
            y,
            col: (x / 2.0) as i32,
            row: (y / 4.0) as i32,
            bright,
            selected: sel == Some(v.hex.as_str()),
            stale: t.is_stale(now),
            emergency,
            notable: t.notable.is_some() || t.watched.is_some(),
            sea: t.is_sea(),
            drone: t.is_drone(),
            sym: t.info.role.symbol(),
            line1,
            line2,
        });
    }

    // Refuelling and formation partners, joined by a line.
    if fx {
        let at: std::collections::HashMap<&str, (f64, f64)> = blips.iter().map(|b| (b.hex.as_str(), (b.x, b.y))).collect();
        for (hex, d) in &app.doing {
            let Some(&a) = at.get(hex.as_str()) else { continue };
            for other in d.aar.iter().chain(d.flight.iter()) {
                if other.as_str() > hex.as_str()
                    && let Some(&b) = at.get(other.as_str())
                {
                    line(&mut cache.lead, &g, a, b, SOLID, &mut 0, true);
                }
            }
        }
    }

    // Bloom: each blip lights the cells round it a little, like phosphor.
    if fx && rich {
        for b in &blips {
            let c = if b.emergency {
                pal.alert
            } else if b.notable {
                pal.warn
            } else if b.sea {
                pal.blip.mix(pal.info, 0.5)
            } else if b.drone {
                pal.blip.mix(pal.warn, 0.45)
            } else {
                pal.blip
            };
            let k = if b.stale { 0.3 } else { b.bright.clamp(0.3, 1.0) };
            for (dx, dy, f) in [(0, 0, 0.32), (-1, 0, 0.14), (1, 0, 0.14), (0, -1, 0.09), (0, 1, 0.09), (-2, 0, 0.05), (2, 0, 0.05), (-1, -1, 0.04), (1, -1, 0.04), (-1, 1, 0.04), (1, 1, 0.04)] {
                let (cx, cy) = (b.col + dx, b.row + dy);
                if cx < 0 || cy < 0 || cx >= g.w as i32 || cy >= g.h as i32 {
                    continue;
                }
                let i = cy as usize * w + cx as usize;
                let add = f * k;
                let cell = &mut cache.bloom[i];
                if add > cell.0 {
                    *cell = (add, c);
                }
            }
        }
    }

    // The beam.
    if sweeping {
        let (s, c) = app.sweep_angle.to_radians().sin_cos();
        let f = if g.open { g.pw.max(g.ph) * 2.0 / g.ry } else { 1.0 };
        let a = (g.cx + g.rx * 0.02 * s, g.cy - g.ry * 0.02 * c);
        let b = (g.cx + g.rx * f * s, g.cy - g.ry * f * c);
        line(&mut cache.beam, &g, a, b, SOLID, &mut 0, true);
    }

    let alt_colors = app.cfg.alt_colors;
    // Compose the dot layers into cells.
    let sweep = app.sweep_angle as f32;
    for row in 0..g.h {
        for col in 0..g.w {
            let i = row as usize * w + col as usize;
            let (beam, vecb, trail) = (cache.beam.bits[i], cache.vector.bits[i], cache.trail.bits[i]);
            let (border, coast, state) = (cache.border.bits[i], cache.coast.bits[i], cache.state.bits[i]);
            let (bezel, ring) = (cache.bezel.bits[i], cache.ring.bits[i]);
            let (ping, hot, lead) = (cache.ping.bits[i], cache.ping_hot.bits[i], cache.lead.bits[i]);
            let term = if cache.night.is_empty() { 0 } else { cache.term.bits[i] };
            let inside = g.open || cache.cell_r[i] <= 1.0;
            let term = if inside { term } else { 0 };
            let bits = beam | vecb | trail | border | coast | state | bezel | ring | ping | hot | lead | term;
            let glow = if sweeping { glow_at(sweep, cache.cell_ang[i], cache.cell_r[i], g.open) } else { 0.0 };
            let dark = cache.night.get(i).copied().unwrap_or(0.0);
            let base = if beam != 0 {
                pal.beam
            } else if hot != 0 {
                pal.alert
            } else if ping != 0 {
                pal.warn
            } else if vecb != 0 {
                pal.vector
            } else if trail != 0 {
                pal.trail
            } else if lead != 0 {
                pal.accent.mix(pal.bg, 0.35)
            } else if term != 0 {
                pal.warn.mix(pal.bg, 0.45)
            } else if border != 0 {
                pal.border
            } else if coast != 0 {
                pal.coast
            } else if bezel != 0 {
                pal.bezel
            } else if state != 0 {
                pal.state
            } else {
                pal.ring
            };
            // The night side's map lines dim; the sweep still lights them as it passes.
            let map_only = beam | vecb | trail | ping | hot | lead | term == 0 && (border | coast | state) != 0;
            let base = if map_only && dark > 0.0 { base.mix(pal.bg, dark * 0.6) } else { base };
            // Trails take the colour of the height they were flown at.
            let base = if alt_colors && trail != 0 && beam | vecb | ping | hot == 0 {
                match cache.trail_alt[i] {
                    -1 => pal.trail.mix(pal.info, 0.5),
                    a if a >= 0 => alt_color(pal, a).mix(pal.bg, 0.25),
                    _ => base,
                }
            } else {
                base
            };
            let fg = if beam != 0 { pal.beam } else { base.mix(pal.beam, glow * 0.75) };
            let bg = if rich {
                let r = cache.cell_r[i];
                let mut b = pal.bg;
                let mut set = false;
                if app.cfg.crt && r <= 1.0 {
                    // The face of the tube: lit a little from the middle, with faint scanlines.
                    b = b.mix(pal.ring, 0.08 * (1.0 - r * r).max(0.0));
                    if row % 2 == 1 {
                        b = b.mix(Rgb(0, 0, 0), 0.22);
                    }
                    set = true;
                }
                if let Some(&cov) = cache.land.get(i)
                    && cov > 0
                    && inside
                {
                    b = b.mix(pal.coast, 0.28 * cov as f32 / 4.0);
                    set = true;
                }
                if set && dark > 0.0 {
                    b = b.mix(pal.bg, dark * 0.45);
                }
                if glow > 0.04 {
                    b = b.mix(pal.glow, glow * 0.5);
                    set = true;
                }
                let (bs, bc) = cache.bloom[i];
                if bs > 0.01 {
                    b = b.mix(bc, bs.min(0.45));
                    set = true;
                }
                if set { b.color() } else { Color::Reset }
            } else if glow > 0.04 {
                pal.bg.mix(pal.glow, glow * 0.5).color()
            } else {
                Color::Reset
            };
            if let Some(cell) = buf.cell_mut((area.x + col, area.y + row)) {
                cell.set_char(if bits == 0 { ' ' } else { char::from_u32(0x2800 + bits as u32).unwrap_or(' ') });
                cell.set_fg(fg.color()).set_bg(bg);
            }
        }
    }

    let mut occ = Occ::new(area.width, area.height);
    let (wi, hi) = (area.width as i32, area.height as i32);

    // Bearing numbers round the bezel.
    for deg in (0..360).step_by(30) {
        let (s, c) = (deg as f64).to_radians().sin_cos();
        let ax = g.cx + (g.rx + 6.0) * s;
        let ay = g.cy - (g.ry + 3.5) * c;
        let (col, row) = ((ax / 2.0).floor() as i32 - 1, (ay / 4.0).floor() as i32);
        let text = format!("{deg:03}");
        if occ.free(col, row, 3) {
            let color = if deg % 90 == 0 { pal.text } else { pal.bezel };
            put(buf, area, col, row, &text, color, deg % 90 == 0);
            occ.mark(col, row, 3);
        }
    }

    // Corner readouts, kept off the round scope.
    let clear_of_circle = |x: i32, y: i32, len: i32| -> bool {
        g.open || (x..x + len).all(|cx| g.rnorm(cx as f64 * 2.0 + 1.0, y as f64 * 4.0 + 2.0) > 1.04)
    };
    let readout = |buf: &mut Buffer, occ: &mut Occ, lines: &[(String, Rgb)], right: bool, bottom: bool| {
        for (i, (text, color)) in lines.iter().enumerate() {
            let len = text.chars().count() as i32;
            let y = if bottom { hi - lines.len() as i32 + i as i32 } else { i as i32 };
            let x = if right { wi - len - 1 } else { 1 };
            if len > 0 && occ.free(x, y, len) && clear_of_circle(x, y, len) {
                put(buf, area, x, y, text, *color, false);
                occ.mark(x, y, len);
            }
        }
    };
    let step = ring_step(g.range_nm);
    let mut tl = vec![
        (format!("RANGE {:>6} NM", fmt_nm(app.range)), pal.text_hi),
        (format!("RINGS {:>6} NM", fmt_nm(step)), pal.text_dim),
    ];
    if l.vectors {
        tl.push((format!("VECTR {:>6}", format!("{:.0} MIN", cache.vector_min)), pal.text_dim));
    }
    tl.push((format!("MAP   {:>6}", if cache.detailed { "1:10M" } else { "1:50M" }), pal.text_dim));
    if app.cfg.daynight {
        let el = geo::sun_sin_elev(app.home, geo::subsolar(now)).clamp(-1.0, 1.0).asin().to_degrees();
        let what = if el > 0.0 { "DAY" } else if el > -6.0 { "DUSK" } else { "NIGHT" };
        tl.push((format!("SUN {:>+4.0}° {what}", el), if el > -6.0 { pal.text_dim } else { pal.info.mix(pal.text_dim, 0.4) }));
    }
    readout(buf, &mut occ, &tl, false, false);
    // The altitude colour key, under the top-left readout.
    if alt_colors && l.trails {
        let y = tl.len() as i32;
        let key = "ALT ━━━━━━━━ 40K";
        let len = key.chars().count() as i32;
        if occ.free(1, y, len) && clear_of_circle(1, y, len) {
            put(buf, area, 1, y, "ALT 0", pal.text_dim, false);
            for k in 0..8 {
                put(buf, area, 6 + k, y, "━", alt_color(pal, k * 5000 + 2500), false);
            }
            put(buf, area, 14, y, " 40K", pal.text_dim, false);
            occ.mark(1, y, len + 2);
        }
    }
    let shown = app.visible.len();
    let sea_in = app.visible.iter().filter(|v| app.tracks.get(&v.hex).is_some_and(|t| t.is_sea())).count();
    let uas_in = app.visible.iter().filter(|v| app.tracks.get(&v.hex).is_some_and(|t| t.is_drone())).count();
    let mut tr = vec![(format!("{} MIL TRACKS", shown - uas_in), pal.text_hi)];
    if uas_in > 0 {
        tr.push((format!("{uas_in} CIVIL DRONE{}", if uas_in == 1 { "" } else { "S" }), pal.warn));
    }
    if app.ships.is_some() || sea_in > 0 {
        tr.push((format!("AIR {} · SEA {sea_in}", shown - sea_in - uas_in), pal.text_dim));
        tr.push((format!("{} AIR WORLDWIDE", app.global_count), pal.text_dim));
    } else {
        tr.push((format!("{} WORLDWIDE", app.global_count), pal.text_dim));
    }
    if let Some(f) = &app.filter {
        tr.push((format!("FILTER {}", f.to_uppercase()), pal.warn));
    }
    if app.follow {
        tr.push(("FOLLOWING".into(), pal.warn));
    }
    readout(buf, &mut occ, &tr, true, false);
    let mut bl = vec![];
    let offset = geo::range_bearing(app.home, app.center);
    if app.cfg.mask_position {
        bl.push(("POSITION MASKED".to_string(), pal.text_dim));
    } else {
        bl.push((format!("CTR {}", geo::fmt_dm(app.center)), pal.text_dim));
        if let Some(m) = crate::mgrs::to_mgrs(app.center.lat, app.center.lon) {
            bl.push((format!("    {m}"), pal.text_dim));
        }
    }
    if offset.0 > 0.05 {
        bl.push((format!("OFFSET {:03.0}° {} NM FROM AO", offset.1, fmt_nm((offset.0 * 10.0).round() / 10.0)), pal.warn));
    }
    readout(buf, &mut occ, &bl, false, true);
    let br = vec![
        (if sweeping { format!("SWEEP {:.1} S  {:.0} RPM", period, 60.0 / period) } else { "SWEEP OFF".into() }, pal.text_dim),
        (format!("{} {}", app.theme_label(), if app.cfg.open_scope { "OPEN" } else { "PPI" }), pal.text_dim),
    ];
    readout(buf, &mut occ, &br, true, true);

    // Range numbers along the 135° radial.
    if l.rings {
        let (s, c) = 135f64.to_radians().sin_cos();
        let mut r = step;
        while r < g.range_nm - 1e-6 {
            let (x, y) = (g.cx + r * g.sx() * s, g.cy - r * g.sy() * c);
            let text = fmt_nm(r);
            let (col, row) = ((x / 2.0) as i32 + 1, (y / 4.0) as i32);
            let len = text.chars().count() as i32;
            if occ.free(col, row, len) {
                put(buf, area, col, row, &text, pal.ring.mix(pal.text, 0.35), false);
                occ.mark(col, row, len);
            }
            r += step;
        }
    }

    // Home, and the view centre when panned away from it.
    if let Some((e, n)) = proj.forward(app.home.lat, app.home.lon) {
        let (x, y) = g.px(e, n);
        if g.visible(x, y) {
            let (col, row) = ((x / 2.0) as i32, (y / 4.0) as i32);
            put(buf, area, col, row, "⌂", pal.text_hi, true);
            occ.mark(col, row, 1);
        }
    }
    if offset.0 > 0.05 {
        let (col, row) = ((g.cx / 2.0) as i32, (g.cy / 4.0) as i32);
        if occ.free(col, row, 1) {
            put(buf, area, col, row, "+", pal.bezel, false);
        }
    }

    // Contacts lost lately: a fading × where they were last seen.
    if fx {
        for gh in &app.ghosts {
            let age = ((now - gh.t) / crate::app::GHOST_S).clamp(0.0, 1.0) as f32;
            let Some((e, n)) = proj.forward(gh.pos.lat, gh.pos.lon) else { continue };
            let (x, y) = g.px(e, n);
            if !g.visible(x, y) {
                continue;
            }
            let (col, row) = ((x / 2.0) as i32, (y / 4.0) as i32);
            let c = pal.text_dim.mix(pal.bg, 0.15 + age * 0.7);
            let c = if gh.sea { c.mix(pal.info, 0.3) } else { c };
            if occ.free(col, row, 1) {
                put(buf, area, col, row, "×", c, false);
                occ.mark(col, row, 1);
                let label = format!("{} LOST", gh.ident);
                let len = label.chars().count() as i32;
                if occ.free(col + 1, row, len + 1) {
                    put(buf, area, col + 2, row, &label, c, false);
                    occ.mark(col + 1, row, len + 1);
                }
            }
        }
    }

    // Blips first (they win every cell), the selected one bracketed.
    match (&cache.lock, sel) {
        (Some((h, _)), Some(s)) if h == s => {}
        (_, Some(s)) => cache.lock = Some((s.to_string(), now)),
        (_, None) => cache.lock = None,
    }
    let lock_k = cache.lock.as_ref().map(|(_, t)| ((now - t) / 0.4).clamp(0.0, 1.0)).unwrap_or(1.0);
    cache.hits.clear();
    blips.sort_by(|a, b| a.bright.total_cmp(&b.bright));
    let blink = (now * 2.0).floor() as i64 % 2 == 0;
    for b in &blips {
        let color = if b.emergency {
            if blink { pal.alert } else { pal.blip_hot }
        } else if b.stale {
            pal.blip_cold.mix(pal.bg, 0.25)
        } else if b.notable {
            blip_color(pal, b.bright).mix(pal.warn, 0.65)
        } else {
            blip_color(pal, b.bright)
        };
        // Ships take on the theme's info colour so they read apart from aircraft at a glance.
        let color = if b.sea && !b.emergency {
            color.mix(pal.info, 0.5)
        } else if b.drone && !b.emergency && !b.notable {
            color.mix(pal.warn, 0.45)
        } else {
            color
        };
        put(buf, area, b.col, b.row, &b.sym.to_string(), color, b.bright > 0.6 || b.selected);
        occ.mark(b.col, b.row, 1);
        if b.selected {
            let c = if blink || lock_k < 1.0 { pal.text_hi } else { pal.accent };
            if fx {
                // Lock-on: corner brackets close in on the track, then hold.
                let ease = 1.0 - (1.0 - lock_k).powi(3);
                let dx = 1 + ((1.0 - ease) * 6.0).round() as i32;
                let dy = 1 + ((1.0 - ease) * 3.0).round() as i32;
                for (cx, cy, ch) in [(-dx, -dy, "┌"), (dx, -dy, "┐"), (-dx, dy, "└"), (dx, dy, "┘")] {
                    put(buf, area, b.col + cx, b.row + cy, ch, c, true);
                    occ.mark(b.col + cx, b.row + cy, 1);
                }
            } else {
                put(buf, area, b.col - 1, b.row, "[", c, true);
                put(buf, area, b.col + 1, b.row, "]", c, true);
                occ.mark(b.col - 1, b.row, 3);
            }
        }
        cache.hits.push((area.x + b.col.clamp(0, wi - 1) as u16, area.y + b.row.clamp(0, hi - 1) as u16, b.hex.clone()));
    }

    // Drone operators: a small triangle (a hollow square for a take-off point), tagged when there's room.
    for (ox, oy, ident, home) in &operators {
        let (col, row) = ((ox / 2.0) as i32, (oy / 4.0) as i32);
        if occ.free(col, row, 1) {
            let c = pal.warn.mix(pal.text, 0.3);
            put(buf, area, col, row, if *home { "▫" } else { "▵" }, c, true);
            occ.mark(col, row, 1);
            let label = format!("{ident} {}", if *home { "HOME" } else { "OP" });
            let len = label.chars().count() as i32;
            if occ.free(col + 1, row, len + 1) {
                put(buf, area, col + 2, row, &label, pal.text_dim.mix(pal.warn, 0.3), false);
                occ.mark(col + 1, row, len + 1);
            }
        }
    }

    // Data tags: selected first, then nearest the centre.
    let mut order: Vec<&Blip> = blips.iter().filter(|b| !b.line1.is_empty()).collect();
    order.sort_by(|a, b| {
        b.selected.cmp(&a.selected).then(b.emergency.cmp(&a.emergency)).then_with(|| {
            let da = (a.x - g.cx).hypot(a.y - g.cy);
            let db = (b.x - g.cx).hypot(b.y - g.cy);
            da.total_cmp(&db)
        })
    });
    for b in order {
        let l1 = b.line1.chars().count() as i32;
        let l2 = b.line2.chars().count() as i32;
        let wb = l1.max(l2);
        let two = l2 > 0;
        let pad = if b.selected { 2 } else { 1 };
        let spots: [(i32, i32); 6] = [
            (b.col + pad + 1, b.row - two as i32),
            (b.col + pad + 1, b.row),
            (b.col - pad - wb, b.row - two as i32),
            (b.col - pad - wb, b.row),
            (b.col - wb / 2, b.row - 1 - two as i32),
            (b.col - wb / 2, b.row + 1),
        ];
        let fits = |occ: &Occ, (x, y): (i32, i32)| occ.free(x, y, l1 + 1) && (!two || occ.free(x, y + 1, l2 + 1));
        let spot = spots.iter().copied().find(|s| fits(&occ, *s));
        let Some((x, y)) = spot else { continue };
        let tag = if b.emergency {
            pal.alert
        } else if b.selected {
            pal.text_hi
        } else if b.notable {
            pal.warn.mix(pal.bg, (0.75 - b.bright).max(0.0) * 0.5)
        } else {
            pal.label.mix(pal.bg, (0.75 - b.bright).max(0.0) * 0.6)
        };
        let tag = if b.sea && !b.emergency && !b.selected {
            tag.mix(pal.info, 0.35)
        } else if b.drone && !b.emergency && !b.selected {
            tag.mix(pal.warn, 0.3)
        } else {
            tag
        };
        put(buf, area, x, y, &b.line1, tag, b.selected);
        occ.mark(x, y, l1 + 1);
        if two {
            put(buf, area, x, y + 1, &b.line2, if b.selected { pal.text } else { pal.text_dim }, false);
            occ.mark(x, y + 1, l2 + 1);
        }
    }

    // The nearest tracks past the edge: a pointer on the rim with who and how far.
    if !g.open {
        for v in &app.beyond {
            let Some(t) = app.tracks.get(&v.hex) else { continue };
            let (dist, brg) = geo::range_bearing(app.center, v.pos);
            let (s, c) = brg.to_radians().sin_cos();
            let (x, y) = (g.cx + g.rx * 0.955 * s, g.cy - g.ry * 0.955 * c);
            let (col, row) = ((x / 2.0) as i32, (y / 4.0) as i32);
            if !occ.free(col, row, 1) {
                continue;
            }
            let selected = sel == Some(v.hex.as_str());
            let color = if selected { pal.text_hi } else if t.is_sea() { pal.text_dim.mix(pal.info, 0.4) } else { pal.text_dim };
            put(buf, area, col, row, arrow(brg), color, true);
            occ.mark(col, row, 1);
            cache.hits.push((area.x + col.clamp(0, wi - 1) as u16, area.y + row.clamp(0, hi - 1) as u16, v.hex.clone()));
            let ident: String = t.c.short_ident().chars().take(8).collect();
            let label = format!("{ident} {}NM", fmt_nm(dist.round()));
            let len = label.chars().count() as i32;
            let spots = if s.abs() < 0.35 {
                let below = if c > 0.0 { row + 1 } else { row - 1 };
                [(col - len / 2, below), (col + 2, row), (col - len - 1, row)]
            } else if s > 0.0 {
                [(col - len - 1, row), (col - len - 1, row + 1), (col - len - 1, row - 1)]
            } else {
                [(col + 2, row), (col + 2, row + 1), (col + 2, row - 1)]
            };
            if let Some(&(lx, ly)) = spots.iter().find(|(lx, ly)| occ.free(*lx - 1, *ly, len + 2) && (g.rnorm(*lx as f64 * 2.0, *ly as f64 * 4.0 + 2.0) < 1.0) && (g.rnorm((*lx + len) as f64 * 2.0, *ly as f64 * 4.0 + 2.0) < 1.0)) {
                put(buf, area, lx, ly, &label, if selected { pal.text_hi } else { pal.text_dim }, selected);
                occ.mark(lx - 1, ly, len + 2);
            }
        }
    }

    // Airfields and cities, in whatever room is left.
    let npp = g.nm_per_px();
    let city_rank = match npp {
        v if v > 12.0 => 1,
        v if v > 6.0 => 2,
        v if v > 3.0 => 3,
        v if v > 1.5 => 4,
        v if v > 0.7 => 6,
        v if v > 0.3 => 7,
        _ => 10,
    };
    let bbox = GeoBox::around(app.center, g.reach_nm());
    let mut placed = 0;
    for p in &app.map.places {
        if placed > 70 {
            break;
        }
        if p.kind == PlaceKind::Installation {
            continue;
        }
        let base = matches!(p.kind, PlaceKind::Airbase | PlaceKind::Heliport);
        let wanted = if base {
            l.bases
                && match p.rank {
                    0 | 1 => npp < 2.2,
                    2 => npp < 0.9,
                    _ => npp < 0.35,
                }
        } else {
            l.cities && (p.rank as i32) <= city_rank
        };
        if !wanted || !bbox.intersects(p.lat, p.lat, p.lon, p.lon) {
            continue;
        }
        let Some((e, n)) = proj.forward(p.lat, p.lon) else { continue };
        let (x, y) = g.px(e, n);
        if !g.visible(x, y) {
            continue;
        }
        let (col, row) = ((x / 2.0) as i32, (y / 4.0) as i32);
        if !occ.free(col, row, 1) {
            continue;
        }
        let long = p.name.to_uppercase().chars().take(22).collect::<String>();
        let name = if base && !p.ident.is_empty() && !p.ident.contains('-') && !occ.free(col + 1, row, long.chars().count() as i32 + 1) && !occ.free(col - long.chars().count() as i32 - 1, row, long.chars().count() as i32 + 1) {
            p.ident.clone()
        } else {
            long
        };
        let len = name.chars().count() as i32;
        let (sym, color) = if base { ("⊕", pal.base) } else if p.kind == PlaceKind::Capital { ("◦", pal.city) } else { ("·", pal.city) };
        let label_at = if occ.free(col + 1, row, len + 1) {
            Some(col + 2)
        } else if occ.free(col - len - 1, row, len + 1) {
            Some(col - len - 1)
        } else {
            None
        };
        match label_at {
            Some(lx) => {
                put(buf, area, col, row, sym, color, false);
                put(buf, area, lx, row, &name, color.mix(pal.bg, 0.12), false);
                occ.mark(col, row, 1);
                occ.mark(lx - 1, row, len + 2);
                placed += 1;
            }
            None if base => {
                put(buf, area, col, row, sym, color, false);
                occ.mark(col, row, 1);
            }
            None => {}
        }
    }

    // US military installations: a bare icon each, in any cell nothing else has taken.
    if l.installations {
        let color = pal.base.mix(pal.bg, 0.2);
        for p in app.map.places.iter().filter(|p| p.kind == PlaceKind::Installation) {
            if !bbox.intersects(p.lat, p.lat, p.lon, p.lon) {
                continue;
            }
            let Some((e, n)) = proj.forward(p.lat, p.lon) else { continue };
            let (x, y) = g.px(e, n);
            if !g.visible(x, y) {
                continue;
            }
            let (col, row) = ((x / 2.0) as i32, (y / 4.0) as i32);
            if occ.free(col, row, 1) {
                put(buf, area, col, row, "▪", color, false);
                occ.mark(col, row, 1);
            }
        }
    }

    if blips.is_empty() && app.snapshots > 0 {
        let text = if app.filter.is_some() { "NO TRACKS MATCH THE FILTER" } else { "NO MILITARY CONTACTS IN RANGE" };
        let len = text.chars().count() as i32;
        let (x, y) = ((wi - len) / 2, (g.cy / 4.0) as i32 + (hi / 6).max(2));
        if occ.free(x, y, len) {
            put(buf, area, x, y, text, pal.text_dim, false);
            occ.mark(x, y, len);
        }
        if let Some(v) = app.beyond.first()
            && let Some(t) = app.tracks.get(&v.hex)
        {
            let near = format!("NEAREST {} {} {:03.0}° {} NM", t.c.ident(), t.type_label(), v.bearing, fmt_nm(v.range.round()));
            let len = near.chars().count() as i32;
            let x = (wi - len) / 2;
            if occ.free(x, y + 1, len) {
                put(buf, area, x, y + 1, &near, pal.text_dim, false);
            }
        }
    } else if app.snapshots == 0 && !app.demo {
        let dots = ".".repeat(((now * 2.0) as usize) % 4);
        let text = format!("ACQUIRING FEED{dots:<3}");
        let len = text.chars().count() as i32;
        put(buf, area, (wi - len) / 2, (g.cy / 4.0) as i32 + 2, &text, pal.text, true);
    }

    if let Some(bn) = &app.banner {
        let text = format!(" {} ", bn.text);
        let len = text.chars().count() as i32;
        let x = ((wi - len) / 2).max(0);
        let (fg, bg) = match bn.kind {
            crate::app::EvKind::Emergency => (pal.bg, if blink { pal.alert } else { pal.warn }),
            crate::app::EvKind::Close | crate::app::EvKind::New | crate::app::EvKind::Notable => (pal.bg, pal.warn),
            _ => (pal.bg, pal.accent),
        };
        put_bg(buf, area, x, 1.min(hi - 1), &text, fg, bg);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_steps_are_round() {
        assert_eq!(ring_step(100.0), 25.0);
        assert_eq!(ring_step(250.0), 50.0);
        assert_eq!(ring_step(150.0), 50.0);
        assert_eq!(ring_step(40.0), 10.0);
        assert_eq!(ring_step(5.0), 1.0);
        assert_eq!(ring_step(2.0), 0.5);
        assert_eq!(ring_step(5000.0), 1000.0);
    }

    #[test]
    fn geometry_is_round_on_screen() {
        // A 9x20 px cell font: dots are 4.5 x 5 px.
        let g = Geom::new(120, 40, 0.9, 100.0, false);
        assert!((g.rx * 0.9 - g.ry).abs() < 1e-9, "same physical radius both ways");
        assert!(g.ry <= g.ph / 2.0 && g.rx <= g.pw / 2.0);
        let (x, y) = g.px(100.0, 0.0);
        assert!((g.rnorm(x, y) - 1.0).abs() < 1e-9);
        assert!(!g.visible(g.px(0.0, 101.0).0, g.px(0.0, 101.0).1));
        assert!(g.visible(g.cx, g.cy));
    }

    #[test]
    fn dots_map_to_braille_bits() {
        let mut d = Dots::default();
        d.reset(2, 1);
        d.set(0.0, 0.0);
        d.set(1.5, 3.9);
        d.set(2.0, 0.0);
        d.set(-1.0, 0.0);
        d.set(4.0, 0.0);
        assert_eq!(d.bits, vec![0x01 | 0x80, 0x01]);
    }

    #[test]
    fn clipped_lines_stay_on_the_canvas() {
        let g = Geom::new(20, 10, 1.0, 10.0, true);
        let mut d = Dots::default();
        d.reset(20, 10);
        line(&mut d, &g, (-100.0, -100.0), (500.0, 500.0), SOLID, &mut 0, false);
        assert!(d.bits.iter().any(|&b| b != 0));
        let mut e = Dots::default();
        e.reset(20, 10);
        line(&mut e, &g, (-100.0, -5.0), (-1.0, -50.0), SOLID, &mut 0, false);
        assert!(e.bits.iter().all(|&b| b == 0), "entirely off canvas");
    }

    #[test]
    fn glow_trails_the_beam() {
        assert!((glow_at(90.0, 90.0, 0.5, false) - 1.0).abs() < 1e-6);
        assert!(glow_at(90.0, 89.0, 0.5, false) < 1.0, "quantised");
        assert!(glow_at(90.0, 60.0, 0.5, false) > glow_at(90.0, 30.0, 0.5, false));
        assert_eq!(glow_at(90.0, 120.0, 0.5, false), 0.0, "nothing ahead of the beam");
        assert_eq!(glow_at(90.0, 90.0, 1.2, false), 0.0, "nothing outside a round scope");
    }

    #[test]
    fn map_zoom_matches_web_map_scales() {
        // About a nautical mile per dot is web-map zoom 6.4.
        assert!((map_zoom(1.0) - 6.4).abs() < 0.05);
        assert!(map_zoom(0.25) > map_zoom(1.0));
    }

    #[test]
    fn vector_length_follows_the_range() {
        assert_eq!(vector_minutes(10.0), 1.0);
        assert_eq!(vector_minutes(100.0), 5.0);
        assert_eq!(vector_minutes(3000.0), 20.0);
    }
}
