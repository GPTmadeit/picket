#!/usr/bin/env python3
"""Builds assets/world.bin.gz, the map that is compiled into picket.

Sources (both public domain):
  * Natural Earth 1:10m and 1:50m vectors: coastlines, lakes, country borders, state and
    province lines, populated places.  https://www.naturalearthdata.com
  * OurAirports: airfields, filtered down to military ones by name.  https://ourairports.com

Usage:
  python3 -I tools/build_map.py [--src DIR] [--out assets/world.bin.gz]

Files missing from --src are downloaded into it first. The output format is described in
src/mapdata.rs, which is the only reader.
"""

import argparse
import csv
import gzip
import json
import os
import re
import struct
import sys
import urllib.request

NE_URL = "https://raw.githubusercontent.com/nvkelso/natural-earth-vector/master/geojson/{}.geojson"
AIRPORTS_URL = "https://davidmegginson.github.io/ourairports-data/airports.csv"

# id, Natural Earth file, geometry kind. Ids 1-9 are the detailed set, 11-19 the overview set.
LAYERS = [
    (1, "ne_10m_coastline", "line"),
    (2, "ne_10m_admin_0_boundary_lines_land", "line"),
    (3, "ne_10m_admin_1_states_provinces_lines", "line"),
    (4, "ne_10m_lakes", "poly"),
    (11, "ne_50m_coastline", "line"),
    (12, "ne_50m_admin_0_boundary_lines_land", "line"),
    (13, "ne_50m_admin_1_states_provinces_lines", "line"),
    (14, "ne_50m_lakes", "poly"),
]
PLACES = "ne_10m_populated_places_simple"

Q = 10_000  # coordinates are stored in units of 1e-4 degree (about 11 m)

KIND_CITY, KIND_CAPITAL, KIND_AIRBASE, KIND_HELIPORT = 0, 1, 2, 3

# Military airfields are picked by name. Phrases match in any case; acronyms only in capitals,
# so the Portuguese word "nas" or a "Raf" surname doesn't count.
MIL_PHRASES = re.compile(
    r"\b(air force base|air force station|air base|airbase|space force base|space base|"
    r"naval air station|naval air facility|naval outlying field|naval station|naval base|"
    r"army air ?field|army heliport|army air station|army helipad|marine corps|"
    r"air national guard|air reserve base|air reserve station|joint base|"
    r"military|militar|base a[ée]rea|fliegerhorst|coast guard air station|air station)\b",
    re.I,
)
MIL_ACRONYMS = re.compile(r"\b(AFB|AFS|SFB|NAS|NAF|NOLF|AAF|AHP|MCAS|MCAF|ANGB|ARB|JB|RAF|RAAF|RCAF|CFB)\b")
NOT_ACTIVE = re.compile(r"\b(former|closed|museum|historic(al)?|disused|abandoned|ultralight)\b", re.I)

SHORTEN = [
    (r"Air National Guard Base", "ANGB"),
    (r"Air Force Base", "AFB"),
    (r"Air Force Station", "AFS"),
    (r"Space Force Base", "SFB"),
    (r"Air Reserve Base", "ARB"),
    (r"Naval Air Station", "NAS"),
    (r"Naval Air Facility", "NAF"),
    (r"Naval Outlying (Landing )?Field", "NOLF"),
    (r"Army Air ?field", "AAF"),
    (r"Army Heliport", "AHP"),
    (r"Marine Corps Air Station", "MCAS"),
    (r"Marine Corps Air Facility", "MCAF"),
    (r"Coast Guard Air Station", "CGAS"),
    (r"Joint Base", "JB"),
    (r"Air Base", "AB"),
    (r"\bAirport\b", ""),
    (r"\bHeliport\b", "HP"),
    (r"\bAirfield\b", "AF"),
]


def fetch(src, name, url):
    path = os.path.join(src, name)
    if not os.path.exists(path):
        print(f"downloading {url}", file=sys.stderr)
        with urllib.request.urlopen(url, timeout=120) as r, open(path + ".part", "wb") as f:
            f.write(r.read())
        os.replace(path + ".part", path)
    return path


def varint(out, v):
    while True:
        b = v & 0x7F
        v >>= 7
        if v:
            out.append(b | 0x80)
        else:
            out.append(b)
            return


def zigzag(v):
    return (v << 1) ^ (v >> 63)


def lines_of(geom, kind):
    if geom is None:
        return []
    t, c = geom["type"], geom["coordinates"]
    if t == "LineString":
        return [c]
    if t == "MultiLineString":
        return c
    if t == "Polygon":
        return c
    if t == "MultiPolygon":
        return [ring for poly in c for ring in poly]
    return []


def quantize(line):
    out = []
    for pt in line:
        lon, lat = pt[0], pt[1]
        q = (round(lat * Q), round(lon * Q))
        if not out or out[-1] != q:
            out.append(q)
    return out


def min_zoom(props):
    for k in ("min_zoom", "MIN_ZOOM"):
        v = props.get(k)
        if isinstance(v, (int, float)):
            return max(0, min(255, round(v * 10)))
    return 0


def encode_layer(layer_id, path, kind):
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    lines = []
    for feat in data["features"]:
        mz = min_zoom(feat.get("properties") or {})
        for line in lines_of(feat.get("geometry"), kind):
            q = quantize(line)
            if len(q) >= 2:
                lines.append((mz, q))
    body = bytearray()
    npts = 0
    for mz, q in lines:
        varint(body, len(q))
        body.append(mz)
        plat, plon = 0, 0
        for lat, lon in q:
            varint(body, zigzag(lat - plat))
            varint(body, zigzag(lon - plon))
            plat, plon = lat, lon
        npts += len(q)
    head = struct.pack("<BII", layer_id, len(lines), npts)
    print(f"layer {layer_id:2d} {os.path.basename(path):48s} {len(lines):6d} lines {npts:8d} points {len(body)/1e6:6.2f} MB", file=sys.stderr)
    return head + bytes(body)


def short_name(name):
    s = re.sub(r"\s*\(.*?\)", "", name)
    s = s.split(" / ")[0]
    for pat, rep in SHORTEN:
        s = re.sub(pat, rep, s, flags=re.I)
    s = re.sub(r"\s+", " ", s).strip(" -,")
    # "Butts AAF Air Field" -> "Butts AAF": the acronym already says what it is.
    if MIL_ACRONYMS.search(s) or re.search(r"\bAB\b", s):
        s = re.sub(r"\s+(Air ?field|Air Field|Field|AF)$", "", s, flags=re.I)
    return s[:28].rstrip(" -,/&")


def cities(path):
    with open(path, encoding="utf-8") as f:
        data = json.load(f)
    out = []
    for feat in data["features"]:
        p = feat["properties"]
        name = (p.get("name") or "").strip()
        if not name:
            continue
        kind = KIND_CAPITAL if p.get("adm0cap") in (1, 1.0, "1") else KIND_CITY
        rank = int(p.get("scalerank") or 10)
        out.append((kind, min(rank, 15), float(p["latitude"]), float(p["longitude"]), name, ""))
    return out


def airbases(path):
    out = []
    rank_of = {"large_airport": 0, "medium_airport": 1, "small_airport": 2, "heliport": 3, "seaplane_base": 3}
    with open(path, encoding="utf-8", newline="") as f:
        for r in csv.DictReader(f):
            if r["type"] not in rank_of:
                continue
            name = r["name"]
            if not (MIL_PHRASES.search(name) or MIL_ACRONYMS.search(name)) or NOT_ACTIVE.search(name):
                continue
            try:
                lat, lon = float(r["latitude_deg"]), float(r["longitude_deg"])
            except ValueError:
                continue
            kind = KIND_HELIPORT if r["type"] == "heliport" else KIND_AIRBASE
            ident = (r.get("icao_code") or r.get("gps_code") or r.get("ident") or "").strip()
            out.append((kind, rank_of[r["type"]], lat, lon, short_name(name), ident[:8]))
    return out


def encode_places(places):
    body = bytearray()
    for kind, rank, lat, lon, name, ident in places:
        n = name.encode("utf-8")[:255]
        i = ident.encode("utf-8")[:255]
        body += struct.pack("<BBii", kind, rank, round(lat * 1e5), round(lon * 1e5))
        body += struct.pack("<B", len(n)) + n + struct.pack("<B", len(i)) + i
    return struct.pack("<I", len(places)) + bytes(body)


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--src", default="map-src", help="where the source files are (or get downloaded to)")
    ap.add_argument("--out", default=os.path.join(os.path.dirname(__file__), "..", "assets", "world.bin.gz"))
    args = ap.parse_args()
    os.makedirs(args.src, exist_ok=True)

    blob = bytearray(b"PKTMAP\x02\x00")
    blob += struct.pack("<I", len(LAYERS))
    for layer_id, name, kind in LAYERS:
        path = fetch(args.src, name + ".geojson", NE_URL.format(name))
        blob += encode_layer(layer_id, path, kind)

    places = cities(fetch(args.src, PLACES + ".geojson", NE_URL.format(PLACES)))
    bases = airbases(fetch(args.src, "airports.csv", AIRPORTS_URL))
    print(f"places: {len(places)} cities, {len(bases)} military airfields", file=sys.stderr)
    blob += encode_places(places + bases)

    with open(args.out, "wb") as f:
        # mtime=0 keeps the output identical for identical input.
        f.write(gzip.compress(bytes(blob), compresslevel=9, mtime=0))
    print(f"wrote {args.out}: {len(blob)/1e6:.2f} MB raw, {os.path.getsize(args.out)/1e6:.2f} MB gzipped", file=sys.stderr)


if __name__ == "__main__":
    main()
