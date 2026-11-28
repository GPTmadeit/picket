//! The built-in map: Natural Earth coastlines, lakes, borders and state lines at two levels of
//! detail, plus cities and military airfields. Built by tools/build_map.py.
//!
//! Format (little-endian, gzipped): b"PKTMAP\x02\x00", u32 layer count, then per layer
//! u8 id, u32 lines, u32 points, and per line a varint point count, a u8 minimum zoom (Natural
//! Earth's min_zoom x 10: the web-map zoom at which the line starts to show), then zigzag-varint
//! deltas of (lat, lon) in 1e-4 degree. Then u32 place count, and per place u8 kind, u8 rank,
//! i32 lat and lon in 1e-5 degree, and two u8-length-prefixed UTF-8 strings (name, ident).
//!
//! Layers 5 and 15 are land, for filling: closed rings, cut into 5° (detailed) or 10° tiles so
//! only the tiles in view need filling. Each ring is filled even-odd and the rings XOR together.

use anyhow::{Context, Result, bail};
use std::io::Read;

static WORLD: &[u8] = include_bytes!("../assets/world.bin.gz");

/// Lines longer than this are split so each piece gets its own bounding box for culling.
const CHUNK: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Coast,
    Border,
    State,
    Lake,
    Land,
}

#[derive(Clone, Copy, Debug)]
pub struct Chunk {
    pub start: u32,
    pub len: u32,
    pub min_lat: f32,
    pub max_lat: f32,
    pub min_lon: f32,
    pub max_lon: f32,
    /// Natural Earth min_zoom x 10.
    pub min_zoom: u8,
}

#[derive(Default)]
pub struct Layer {
    /// (lat, lon) in degrees.
    pub pts: Vec<[f32; 2]>,
    pub chunks: Vec<Chunk>,
    /// Each whole line (ring) with its bounding box, for filling.
    pub lines: Vec<Chunk>,
}

impl Layer {
    pub fn points(&self, c: &Chunk) -> &[[f32; 2]] {
        &self.pts[c.start as usize..(c.start + c.len) as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaceKind {
    City,
    Capital,
    Airbase,
    Heliport,
    /// A US military installation (DoD MIRTA); `ident` is the service.
    Installation,
}

#[derive(Clone, Debug)]
pub struct Place {
    pub kind: PlaceKind,
    /// Lower is more important (Natural Earth scalerank; 0-3 for airfield size).
    pub rank: u8,
    pub lat: f64,
    pub lon: f64,
    pub name: String,
    pub ident: String,
}

pub struct MapData {
    /// Indexed by `Kind as usize`.
    pub detail: [Layer; 5],
    pub overview: [Layer; 5],
    pub places: Vec<Place>,
}

impl MapData {
    pub fn layer(&self, kind: Kind, detailed: bool) -> &Layer {
        if detailed { &self.detail[kind as usize] } else { &self.overview[kind as usize] }
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len()).context("map data is truncated")?;
        let s = &self.b[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn varint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let b = self.u8()?;
            v |= ((b & 0x7f) as u64) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
            if shift > 63 {
                bail!("bad varint in map data");
            }
        }
    }
    fn zigzag(&mut self) -> Result<i64> {
        let v = self.varint()?;
        Ok(((v >> 1) as i64) ^ -((v & 1) as i64))
    }
    fn string(&mut self) -> Result<String> {
        let n = self.u8()? as usize;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

fn push_chunks(layer: &mut Layer, line_start: usize, min_zoom: u8) {
    let end = layer.pts.len();
    let (mut a, mut b, mut c, mut d) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
    for p in &layer.pts[line_start..end] {
        a = a.min(p[0]);
        b = b.max(p[0]);
        c = c.min(p[1]);
        d = d.max(p[1]);
    }
    layer.lines.push(Chunk { start: line_start as u32, len: (end - line_start) as u32, min_lat: a, max_lat: b, min_lon: c, max_lon: d, min_zoom });
    let mut s = line_start;
    while s + 1 < end {
        let e = (s + CHUNK).min(end);
        let pts = &layer.pts[s..e];
        let (mut a, mut b, mut c, mut d) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for p in pts {
            a = a.min(p[0]);
            b = b.max(p[0]);
            c = c.min(p[1]);
            d = d.max(p[1]);
        }
        layer.chunks.push(Chunk { start: s as u32, len: (e - s) as u32, min_lat: a, max_lat: b, min_lon: c, max_lon: d, min_zoom });
        // Chunks of one line share their end point so the line has no gaps.
        s = e - 1;
    }
}

pub fn decode(raw: &[u8]) -> Result<MapData> {
    let mut r = Reader { b: raw, at: 0 };
    if r.take(8)? != b"PKTMAP\x02\x00" {
        bail!("not a picket map file");
    }
    let mut detail: [Layer; 5] = Default::default();
    let mut overview: [Layer; 5] = Default::default();
    let layers = r.u32()?;
    for _ in 0..layers {
        let id = r.u8()?;
        let lines = r.u32()?;
        let points = r.u32()?;
        let slot = match id {
            1..=5 => &mut detail[id as usize - 1],
            11..=15 => &mut overview[id as usize - 11],
            _ => bail!("unknown map layer {id}"),
        };
        slot.pts.reserve(points as usize);
        for _ in 0..lines {
            let n = r.varint()? as usize;
            let min_zoom = r.u8()?;
            let start = slot.pts.len();
            let (mut lat, mut lon) = (0i64, 0i64);
            for _ in 0..n {
                lat += r.zigzag()?;
                lon += r.zigzag()?;
                slot.pts.push([lat as f32 / 1e4, lon as f32 / 1e4]);
            }
            push_chunks(slot, start, min_zoom);
        }
    }
    let n = r.u32()? as usize;
    let mut places = Vec::with_capacity(n);
    for _ in 0..n {
        let kind = match r.u8()? {
            0 => PlaceKind::City,
            1 => PlaceKind::Capital,
            2 => PlaceKind::Airbase,
            4 => PlaceKind::Installation,
            _ => PlaceKind::Heliport,
        };
        let rank = r.u8()?;
        let lat = r.i32()? as f64 / 1e5;
        let lon = r.i32()? as f64 / 1e5;
        let name = r.string()?;
        let ident = r.string()?;
        places.push(Place { kind, rank, lat, lon, name, ident });
    }
    // Most important first, so labels claim space in that order.
    places.sort_by_key(|p| (p.rank, p.kind != PlaceKind::Capital));
    Ok(MapData { detail, overview, places })
}

pub fn load() -> Result<MapData> {
    let mut raw = Vec::with_capacity(5 << 20);
    flate2::read::GzDecoder::new(WORLD).read_to_end(&mut raw).context("unpacking the built-in map")?;
    decode(&raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_map_loads_with_every_layer() {
        let m = load().unwrap();
        for detailed in [true, false] {
            for k in [Kind::Coast, Kind::Border, Kind::State, Kind::Lake, Kind::Land] {
                let l = m.layer(k, detailed);
                assert!(l.pts.len() > 5_000, "{k:?} detailed={detailed} has {} points", l.pts.len());
                assert!(l.chunks.iter().all(|c| c.len >= 2 && c.len as usize <= CHUNK));
            }
        }
        assert!(m.places.iter().filter(|p| p.kind == PlaceKind::Airbase).count() > 500);
        assert!(m.places.iter().any(|p| p.name == "Denver"));
        assert!(m.places.iter().any(|p| p.ident == "KSKA"), "Fairchild AFB is in the airfield list");
        // US state lines show from far out; English counties only close in.
        let states = m.layer(Kind::State, true);
        let near = |lat: f32, lon: f32| states.chunks.iter().filter(|c| (c.min_lat - lat).abs() < 1.0 && (c.min_lon - lon).abs() < 1.0).map(|c| c.min_zoom).collect::<Vec<_>>();
        assert!(near(41.0, -104.0).iter().all(|&z| z <= 30), "Colorado/Wyoming");
        assert!(near(52.5, -1.9).iter().any(|&z| z >= 80), "English Midlands");
        // US installations: hundreds, all in US states and territories, each with a service.
        let sites: Vec<_> = m.places.iter().filter(|p| p.kind == PlaceKind::Installation).collect();
        assert!(sites.len() > 500, "{} installations", sites.len());
        assert!(sites.iter().all(|p| !p.ident.is_empty() && p.lat > 10.0 && p.lat < 72.0));
        assert!(sites.iter().any(|p| p.name.contains("Fort Carson")));
        // Land tiles stay inside their tile.
        let land = m.layer(Kind::Land, true);
        assert!(land.lines.iter().all(|l| l.max_lat - l.min_lat <= 5.01 && l.max_lon - l.min_lon <= 5.01));
        assert!(land.lines.len() > 1000);
        let ok = m.detail[0].pts.iter().all(|p| p[0].abs() <= 90.0 && p[1].abs() <= 180.0);
        assert!(ok, "coordinates in range");
    }

    #[test]
    fn rejects_garbage() {
        assert!(decode(b"nope").is_err());
        assert!(decode(b"PKTMAP\x02\x00\x05\x00\x00\x00").is_err(), "truncated");
        assert!(decode(b"PKTMAP\x01\x00\x00\x00\x00\x00").is_err(), "old format");
    }
}
