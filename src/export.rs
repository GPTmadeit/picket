//! Exports for working a picture up elsewhere: KML for Google Earth, GeoJSON for QGIS or
//! any web map, CSV for a spreadsheet. `x` in the scope writes what's on it now (with each
//! contact's recent track); `picket export` writes the recorded breadcrumbs of the last hours.
//! Files land in ~/.local/state/picket/exports (or `--out`), on this machine only: they hold
//! positions near you, so think before sharing them.

use crate::geo::LatLon;
use anyhow::{Context, Result};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// One contact, ready to write.
#[derive(Clone, Debug)]
pub struct Item {
    pub id: String,
    pub ident: String,
    /// "air", "sea" or "uas".
    pub kind: String,
    pub role: String,
    pub what: String,
    pub country: String,
    pub pos: LatLon,
    pub t: f64,
    pub alt_ft: Option<i32>,
    pub gs_kt: Option<f64>,
    pub track: Option<f64>,
    pub flags: String,
    pub sources: String,
    /// Older positions first: (time, position, altitude).
    pub path: Vec<(f64, LatLon, Option<i32>)>,
    /// A drone's operator or take-off point.
    pub operator: Option<LatLon>,
}

fn iso(t: f64) -> String {
    chrono::DateTime::from_timestamp(t as i64, 0).map(|d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string()).unwrap_or_default()
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn csv(s: &str) -> String {
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() }
}

pub fn kml(items: &[Item], title: &str) -> String {
    let mut k = String::new();
    let _ = write!(
        k,
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<kml xmlns=\"http://www.opengis.net/kml/2.2\" xmlns:gx=\"http://www.google.com/kml/ext/2.2\">\n<Document><name>{}</name>\n\
         <Style id=\"air\"><IconStyle><color>ff00ff66</color><Icon><href>http://maps.google.com/mapfiles/kml/shapes/airports.png</href></Icon></IconStyle><LineStyle><color>ff00ff66</color><width>2</width></LineStyle></Style>\n\
         <Style id=\"sea\"><IconStyle><color>ffffcc00</color><Icon><href>http://maps.google.com/mapfiles/kml/shapes/ferry.png</href></Icon></IconStyle><LineStyle><color>ffffcc00</color><width>2</width></LineStyle></Style>\n\
         <Style id=\"uas\"><IconStyle><color>ff0099ff</color><Icon><href>http://maps.google.com/mapfiles/kml/shapes/heliport.png</href></Icon></IconStyle><LineStyle><color>ff0099ff</color><width>2</width></LineStyle></Style>\n",
        xml(title)
    );
    for it in items {
        let alt_m = it.alt_ft.map(|a| a as f64 * 0.3048).unwrap_or(0.0);
        let mode = if it.kind == "sea" || it.alt_ft.is_none() { "clampToGround" } else { "absolute" };
        let mut desc = format!("{} · {}\nID {}", it.role, it.what, it.id);
        if !it.country.is_empty() {
            desc.push_str(&format!(" · {}", it.country));
        }
        if let Some(a) = it.alt_ft {
            desc.push_str(&format!("\nALT {a} ft"));
        }
        if let Some(g) = it.gs_kt {
            desc.push_str(&format!("\nGS {g:.0} kt"));
        }
        if !it.flags.is_empty() {
            desc.push_str(&format!("\nFLAGS {}", it.flags));
        }
        desc.push_str(&format!("\nSEEN {} via {}", iso(it.t), it.sources));
        let _ = write!(
            k,
            "<Folder><name>{}</name>\n<Placemark><name>{}</name><TimeStamp><when>{}</when></TimeStamp><styleUrl>#{}</styleUrl><description>{}</description><Point><altitudeMode>{mode}</altitudeMode><coordinates>{:.6},{:.6},{alt_m:.0}</coordinates></Point></Placemark>\n",
            xml(&it.ident),
            xml(&it.ident),
            iso(it.t),
            xml(&it.kind),
            xml(&desc),
            it.pos.lon,
            it.pos.lat
        );
        if it.path.len() >= 2 {
            let _ = write!(k, "<Placemark><name>{} track</name><styleUrl>#{}</styleUrl><gx:Track><altitudeMode>{mode}</altitudeMode>", xml(&it.ident), xml(&it.kind));
            for (t, _, _) in &it.path {
                let _ = write!(k, "<when>{}</when>", iso(*t));
            }
            for (_, p, a) in &it.path {
                let _ = write!(k, "<gx:coord>{:.6} {:.6} {:.0}</gx:coord>", p.lon, p.lat, a.map(|a| a as f64 * 0.3048).unwrap_or(0.0));
            }
            k.push_str("</gx:Track></Placemark>\n");
        }
        if let Some(op) = it.operator {
            let _ = write!(
                k,
                "<Placemark><name>{} operator</name><Point><coordinates>{:.6},{:.6},0</coordinates></Point></Placemark>\n<Placemark><name>{} link</name><styleUrl>#uas</styleUrl><LineString><altitudeMode>clampToGround</altitudeMode><coordinates>{:.6},{:.6},0 {:.6},{:.6},0</coordinates></LineString></Placemark>\n",
                xml(&it.ident),
                op.lon,
                op.lat,
                xml(&it.ident),
                op.lon,
                op.lat,
                it.pos.lon,
                it.pos.lat
            );
        }
        k.push_str("</Folder>\n");
    }
    k.push_str("</Document></kml>\n");
    k
}

pub fn geojson(items: &[Item]) -> String {
    use serde_json::{Value, json};
    let mut feats: Vec<Value> = vec![];
    for it in items {
        let props = json!({
            "id": it.id, "ident": it.ident, "kind": it.kind, "role": it.role, "type": it.what, "country": it.country,
            "time": iso(it.t), "alt_ft": it.alt_ft, "gs_kt": it.gs_kt, "track": it.track, "flags": it.flags, "sources": it.sources,
        });
        feats.push(json!({"type": "Feature", "geometry": {"type": "Point", "coordinates": [it.pos.lon, it.pos.lat]}, "properties": props}));
        if it.path.len() >= 2 {
            let coords: Vec<Value> = it.path.iter().map(|(_, p, _)| json!([p.lon, p.lat])).collect();
            let times: Vec<String> = it.path.iter().map(|(t, _, _)| iso(*t)).collect();
            feats.push(json!({"type": "Feature", "geometry": {"type": "LineString", "coordinates": coords}, "properties": {"id": it.id, "ident": it.ident, "kind": it.kind, "track_of": it.id, "times": times}}));
        }
        if let Some(op) = it.operator {
            feats.push(json!({"type": "Feature", "geometry": {"type": "Point", "coordinates": [op.lon, op.lat]}, "properties": {"id": format!("{}.operator", it.id), "ident": format!("{} operator", it.ident), "kind": "operator", "operator_of": it.id}}));
        }
    }
    serde_json::to_string_pretty(&json!({"type": "FeatureCollection", "features": feats})).unwrap_or_default()
}

pub fn csv_text(items: &[Item]) -> String {
    let mut s = String::from("time_utc,id,ident,kind,role,type,country,lat,lon,alt_ft,gs_kt,track,flags,sources,operator_lat,operator_lon\n");
    for it in items {
        let o = |v: Option<String>| v.unwrap_or_default();
        let _ = writeln!(
            s,
            "{},{},{},{},{},{},{},{:.6},{:.6},{},{},{},{},{},{},{}",
            iso(it.t),
            csv(&it.id),
            csv(&it.ident),
            it.kind,
            it.role,
            csv(&it.what),
            it.country,
            it.pos.lat,
            it.pos.lon,
            o(it.alt_ft.map(|a| a.to_string())),
            o(it.gs_kt.map(|g| format!("{g:.0}"))),
            o(it.track.map(|g| format!("{g:.0}"))),
            csv(&it.flags),
            csv(&it.sources),
            o(it.operator.map(|p| format!("{:.6}", p.lat))),
            o(it.operator.map(|p| format!("{:.6}", p.lon)))
        );
    }
    s
}

pub fn default_dir() -> Option<PathBuf> {
    crate::sightings::path().and_then(|p| p.parent().map(|d| d.join("exports")))
}

/// Writes the chosen formats ("kml", "geojson", "csv" or "all") into `dir`, named by the time.
pub fn write(items: &[Item], dir: &Path, formats: &str, title: &str, now: f64) -> Result<Vec<PathBuf>> {
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let stamp = chrono::DateTime::from_timestamp(now as i64, 0).map(|d| d.format("%Y%m%d-%H%M%S").to_string()).unwrap_or_default();
    let want = |f: &str| formats == "all" || formats.split(',').any(|x| x.trim().eq_ignore_ascii_case(f));
    let mut out = vec![];
    for (ext, body) in [("kml", want("kml").then(|| kml(items, title))), ("geojson", want("geojson").then(|| geojson(items))), ("csv", want("csv").then(|| csv_text(items)))] {
        if let Some(b) = body {
            let p = dir.join(format!("picket-{stamp}.{ext}"));
            std::fs::write(&p, b).with_context(|| format!("writing {}", p.display()))?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
            }
            out.push(p);
        }
    }
    anyhow::ensure!(!out.is_empty(), "no format chosen: kml, geojson, csv or all");
    Ok(out)
}

/// The scope's tracks as export items.
pub fn from_track(t: &crate::tracks::Track, pos: LatLon, now: f64) -> Item {
    let kind = if t.is_sea() {
        "sea"
    } else if t.is_drone() {
        "uas"
    } else {
        "air"
    };
    Item {
        id: t.c.ship.as_ref().map(|s| s.mmsi.to_string()).unwrap_or_else(|| t.c.hex.clone()),
        ident: t.c.ident(),
        kind: kind.into(),
        role: t.info.role.code().into(),
        what: t.type_name(),
        country: t.country.unwrap_or("").into(),
        pos,
        t: now,
        alt_ft: t.alt_ft(),
        gs_kt: t.c.gs,
        track: t.c.track,
        flags: crate::osint::Flag::of(t.flags).iter().map(|f| f.tag()).collect::<Vec<_>>().join(" "),
        sources: crate::feed::FeedId::names_of(t.c.feeds),
        path: t.hist.iter().map(|h| (h.t, h.pos, h.alt)).collect(),
        operator: t.c.drone.as_ref().and_then(|d| d.op_pos),
    }
}

/// The recorded breadcrumbs since `since` as export items.
pub fn from_trails(trails: &[crate::sightings::Trail]) -> Vec<Item> {
    let mut v = vec![];
    for tr in trails {
        let Some(&(t, lat, lon, alt)) = tr.pts.last() else { continue };
        v.push(Item {
            id: tr.id.clone(),
            ident: tr.ident.clone(),
            kind: tr.kind.clone(),
            role: tr.role.clone(),
            what: tr.typ.clone().unwrap_or_default(),
            country: String::new(),
            pos: LatLon::new(lat, lon),
            t,
            alt_ft: alt,
            gs_kt: None,
            track: None,
            flags: String::new(),
            sources: "log".into(),
            path: tr.pts.iter().map(|p| (p.0, LatLon::new(p.1, p.2), p.3)).collect(),
            operator: None,
        });
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> Item {
        Item {
            id: "ae1460".into(),
            ident: "RCH871 & co".into(),
            kind: "air".into(),
            role: "TPT".into(),
            what: "C-17, Globemaster".into(),
            country: "US".into(),
            pos: LatLon::new(38.8, -104.7),
            t: 1_795_602_817.0,
            alt_ft: Some(32000),
            gs_kt: Some(451.0),
            track: Some(72.0),
            flags: "GNSS".into(),
            sources: "ADSB.FI+SDR".into(),
            path: vec![(1_795_602_800.0, LatLon::new(38.7, -104.8), Some(31000)), (1_795_602_817.0, LatLon::new(38.8, -104.7), Some(32000))],
            operator: None,
        }
    }

    #[test]
    fn formats_hold_together() {
        let k = kml(&[item()], "picket test");
        assert!(k.contains("<name>RCH871 &amp; co</name>"));
        assert!(k.contains("<coordinates>-104.700000,38.800000,9754</coordinates>"));
        assert_eq!(k.matches("<when>").count(), 3, "the placemark's time and two track points");
        let g: serde_json::Value = serde_json::from_str(&geojson(&[item()])).unwrap();
        assert_eq!(g["features"].as_array().unwrap().len(), 2);
        assert_eq!(g["features"][0]["geometry"]["coordinates"][0], -104.7);
        let c = csv_text(&[item()]);
        let row = c.lines().nth(1).unwrap();
        assert!(row.contains("\"C-17, Globemaster\""), "{row}");
        assert!(row.starts_with("2026-11-25T10:33:37Z,ae1460,RCH871 & co,air"));
        let dir = tempfile::tempdir().unwrap();
        let files = write(&[item()], dir.path(), "all", "t", 1_795_602_817.0).unwrap();
        assert_eq!(files.len(), 3);
        assert!(write(&[item()], dir.path(), "pdf", "t", 1.0).is_err());
    }
}
