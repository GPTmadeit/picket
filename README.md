# picket

An old-school radar scope for your terminal that shows the military aircraft and ships around you, from any country.

Give it an address or coordinates and it draws a plan-position indicator in braille dots: a rotating sweep with phosphor afterglow, range rings and a bearing scale, coastlines, country borders and state lines. Military traffic lights up as the beam passes over it, with tags, history trails and velocity leaders. It's named after the radar pickets: the ships and aircraft that stood out ahead of a fleet to watch the sky.

![picket in the Omarchy Matrix theme](docs/scope.png)

## What it does

- **Live military aircraft** from two free community ADS-B networks, [adsb.fi](https://adsb.fi) and [adsb.lol](https://adsb.lol), fused into one picture. When both see the same aircraft, the fresher position wins. Every air force their databases know is included, not just the US.
- **Military ships** from AIS: navy, coast guard and auxiliary vessels of any nation, picked out by AIS type 35 ("military operations"), a hull prefix in the name (USS, USNS, USCGC or CG, HMCS, CCGS, HMS, RFA, FGS, HNLMS, JS, INS, TCG and about fifty more), or a name that says so ("GERMAN WARSHIP F261", "SWE COAST GUARD 031"). Worldwide through [aisstream.io](https://aisstream.io) with a free key, and in the northern Baltic through Finland's [Digitraffic](https://www.digitraffic.fi/en/marine-traffic/) with no key at all.
- **Your own receivers.** Plug in an RTL-SDR running readsb, dump1090 or tar1090 and picket adds what it hears to the network feeds: military aircraft picked out by the database flag, the address blocks air forces use and military callsigns, plus anything flying as a drone. An AIS receiver (AIS-catcher, rtl_ais, a dAISy) adds ships the same way. See [Your own receivers](#your-own-receivers-sdr).
- **Civilian drones, from Remote ID.** Every drone sold in the US since 2022 and in the EU since 2024 broadcasts its serial number, position, height and speed, and where its operator is standing. picket hears it through your computer's Bluetooth, an ESP32 receiver, or DragonSync/WarDragon over Cursor on Target, draws the drone and a dotted line to its operator, and alerts when one comes near. See [Civilian drones](#civilian-drones-remote-id).
- **OSINT tools.** A **watchlist** (`w`, or `picket watchlist add`) that fires wherever in the world a watched tail number, callsign, MMSI, ship name or drone serial turns up. **Lookup links** (`O`) to adsb.fi, ADS-B Exchange, Planespotters, hexdb, MarineTraffic, VesselFinder and a map. **Anomaly flags** for positions that jump further than the contact could travel, aircraft reporting low GNSS integrity (often jamming or spoofing nearby; your own receiver also warns when many aircraft around you lose it at once), IMO numbers that fail their check digit, MMSIs no real ship carries, ships renamed underway, and drones above 120 m. **Exports** (`x`, or `picket export`) to KML for Google Earth, GeoJSON for QGIS, and CSV. **Cursor on Target out** to ATAK, WinTAK or iTAK on your network. Every track card says which feeds and receivers heard it, and what an unusual squawk means.
- **Never a blank screen without a reason.** When nothing is in range, arrows on the rim point at the nearest military contacts outside it, with their distance, and the panel shows how many military aircraft are up in each part of the world.
- **Most notable, ranked.** Press `e` for the most notable military aircraft and ships up right now anywhere in the world, and the most notable ones that came near you in the last day. Emergencies rank first, then rare and strategic aircraft (E-4B Nightwatch, Air Force One and Special Air Mission flights, E-6B TACAMO, B-2, B-52, RC-135, U-2, RQ-4, AWACS, Tu-95 and Tu-160), then role, with a bonus for coming close. Rare aircraft get their own `RARE` alert when they come into view.
- **A sightings log.** Everything that comes within 150 NM of you is logged on your PC, with when, how close and how high. `picket log` shows what passed by while you weren't looking.
- **`picket watch`** keeps watch without the screen. It logs sightings and sends a desktop notification for traffic near you, emergency squawks and rare aircraft. On Linux, `picket watch --install` runs it in the background whenever you're logged in.
- **A proper scope.** The sweep paints targets as it passes and they fade until the next turn. History dots show where each aircraft has been, and leaders show where it will be in a few minutes. Every aircraft gets a role symbol: fighter, tanker, transport, ISR, helicopter, trainer, drone and so on.
- **Reads what they're doing.** picket spots aircraft **orbiting** on station (tankers and ISR), flying in **formation**, **refuelling** from a tanker, and on **approach** to or just **departed** from a military airfield. It tags them on the scope (`ORB`, `FLT2`, `AAR`, `APP`, `DEP`), draws a line between refuelling and formation partners, notes it on the track card, logs it (`ACT`), and ranks them higher under "most notable".
- **Replay.** Press `r` to fly the last day near you again on the scope at 600× speed: 24 hours in under three minutes. Every contact follows the path it flew, with trails, tags and activity. A timeline at the bottom shows when traffic came by. `space` pauses, `←` `→` jump 10 minutes (shift: an hour), `<` `>` change speed, and `r` goes back to live, caught up.
- **Intel.** Press `i` (or run `picket stats`) for 30 days of your sightings log: a bar chart of the busiest hours of the day, a breakdown by weekday, the top types, flags and callsigns that come by, the closest pass ever, and the rare ones. Handy when the sky is often empty and you want to know when to look.
- **Effects:** a ripple spreads from a contact as the beam paints it: new contacts, rare aircraft, and emergencies (in red). Selecting a track locks corner brackets onto it and draws a dotted bearing line from your home. A contact that drops off the feeds leaves a fading `× LOST` mark where it was last seen.
- **Day and night:** zoomed out past about 400 NM, the scope draws the day/night line and dims the map on the night side. A corner readout gives the sun's elevation at your AO.
- **Maps:** coastlines and lakes, country borders, and dashed state and province lines (from Natural Earth). Land is filled with a faint tint, like a chart. Cities and about 1,500 military airfields are labelled as you zoom in, and about 800 US military installations (Army, Navy, Air Force, Marine Corps, Guard and Reserve) show as a small `▪`. Finer boundaries, such as English counties, only appear once you're close enough for them to be useful.
- **Zoom** from 2 NM out to 5,000 NM with smooth easing. **Pan** with the arrow keys or by dragging. **Follow** a track to keep it centred.
- **A track card** for the selected aircraft. It shows callsign, type, registration, country of registration, operator, altitude and climb, selected altitude, speed and Mach, squawk, data source and age, range and bearing from you, closest point of approach, position in lat/lon and MGRS, and an altitude profile. For a ship, it shows the name, MMSI, radio call sign, flag, service, AIS ship type, navigational status, length and beam, speed, course and heading, and destination.
- **Alerts** when traffic comes inside your alert radius (25 NM by default) or squawks 7500, 7600 or 7700. Each one gets a banner, an entry in the log and, if you want, the terminal bell.
- **Themes:** green phosphor, amber, sonar blue and red night-ops. **omarchy** uses your current [Omarchy](https://omarchy.org) desktop theme and follows it live when you switch themes.
- **Light on resources:** about 4% of one core at 20 fps on an old Xeon, with fewer redraws when nothing is moving.

| | |
|---|---|
| ![night-ops theme with an emergency squawk](docs/alert.png) | ![amber theme, open scope](docs/amber.png) |

| | |
|---|---|
| ![a civil drone and its operator, from Remote ID (demo traffic)](docs/drones.png) | ![looking a contact up, with a GNSS flag on the card (demo traffic)](docs/osint.png) |

![refuelling, a formation and orbits, read from the tracks (demo traffic)](docs/activity.png)

![filled land, phosphor bloom and US installations at 1,200 NM (demo traffic)](docs/look.png)

![replaying the last day (demo traffic)](docs/replay.png)

![the most notable view (demo traffic)](docs/notable.png)

| | |
|---|---|
| ![lock-on and ripples (demo traffic)](docs/lockon.png) | ![the day/night line at 3,000 NM](docs/daynight.png) |

![ships and aircraft off Norfolk, Virginia (demo traffic)](docs/ships.png)

## Install

Linux (Intel/AMD):

```sh
curl -Lo ~/.local/bin/picket https://github.com/GPTmadeit/picket/releases/latest/download/picket-x86_64-unknown-linux-gnu
chmod +x ~/.local/bin/picket
picket
```

Builds for ARM Linux, macOS (Apple silicon and Intel) and Windows are on the [releases page](https://github.com/GPTmadeit/picket/releases/latest). It needs a terminal with Unicode and, ideally, true colour. That covers foot, Alacritty, Ghostty, kitty, WezTerm, GNOME Terminal, iTerm2 and Windows Terminal.

## Update

```sh
picket update
```

This downloads the latest release for your platform, checks it against the release's `SHA256SUMS.txt`, and replaces itself. The scope also tells you in its footer when a new version is out.

## Use

The first time you start `picket` it asks for your area of operations: an address, a town, or coordinates. That's remembered from then on. You can also give it on the command line:

```sh
picket --at "Colorado Springs, CO"
picket --at "38.80, -104.70" --range 150
picket --theme amber
picket demo                 # invented traffic, for when the sky is quiet
picket list                 # print what's in range and exit (add --json for scripts)
picket stats                # busiest hours and days, top types, flags and callsigns (--days 90)
picket log                  # what came within range in the last 24 h (--top: most notable first, --hours 168: a week)
picket watch                # no screen: log sightings and pop up alerts (--all: every new contact)
picket watch --install      # Linux: run that in the background whenever you're logged in (--uninstall removes it)
picket ais-key KEY          # turn on ships worldwide (see below)
```

### Ships

Ships in the northern Baltic show up with no setup. For everywhere else, picket needs a free key from aisstream.io:

1. Go to [aisstream.io](https://aisstream.io) and sign in with GitHub.
2. Open **API Keys** and create one.
3. Press `a` in the scope and paste it, or run `picket ais-key YOUR_KEY`.

The key is kept only in your settings file, which picket makes readable by you alone. aisstream.io can be slow: when it's busy, the connection takes up to half a minute and the footer shows `AIS ◌` meanwhile. If it doesn't answer at all, the footer shows `AIS ○`, the help screen says why, and picket keeps retrying in the background.

aisstream.io's coverage comes from volunteer receivers, so it's patchy. Expect harbours and busy coasts to be well covered and open sea hardly at all. Many navy ships also sail with AIS off. Coast Guard cutters, auxiliaries and ships in port are what you'll see most.

### Your own receivers (SDR)

Add them to `config.toml` under `[sdr]`, then run `picket sources` to check that each one is heard:

```toml
[sdr]
# ADS-B: readsb, dump1090-fa or tar1090's aircraft.json, or any program with SBS-1 (BaseStation) output.
adsb = ["http://127.0.0.1:8080/data/aircraft.json"]   # or "sbs://127.0.0.1:30003"
# AIS as NMEA !AIVDM sentences: AIS-catcher (-u 127.0.0.1 10110), rtl_ais, OpenCPN, a dAISy on USB.
ais = ["udp://0.0.0.0:10110"]                          # or "tcp://host:port", "serial:///dev/ttyUSB0@38400"
# Drone Remote ID (see below).
remote_id = ["ble"]
```

- **ADS-B:** the JSON is polled every second. With tar1090 it's usually `http://host/tar1090/data/aircraft.json`, with dump1090-fa's SkyAware `http://host/skyaware/data/aircraft.json` (or port 8080); any URL your browser can open works. A receiver hears every aircraft in range, so picket keeps the military ones (readsb's military database flag when it has one, the ICAO address blocks set aside for air forces, and callsigns like `RCH`, `ASCOT`, `NATO` followed by a number) and anything broadcasting emitter category B6 (unmanned). The rest is only counted. Where the same aircraft is also on adsb.fi or adsb.lol, the two are merged and the card says `VIA ADSB.FI+SDR`.
- **GNSS interference:** your receiver sees every aircraft around you, which makes it a GPS-jamming detector. When a quarter or more of the airborne aircraft it hears report low position integrity, or readsb notices them losing GPS, picket logs and announces `GNSS INTERFERENCE?`. The help screen shows the running count.
- **AIS:** types 1–3, 5, 18, 19, 24 and 27 are decoded, with multi-sentence messages reassembled and checksums checked. Ships heard by your receiver join those from aisstream and Digitraffic; you can run with only your own receiver by setting `ship_feeds = []`.

### Civilian drones (Remote ID)

Remote ID (ASTM F3411, the FAA rule and the EU's direct remote identification) is broadcast over Bluetooth and Wi-Fi. Range is a few hundred metres to a couple of kilometres, so these are drones near one of your receivers. picket decodes every message type: Basic ID (serial number or registration), Location (position, height above ground or take-off, speed, climb), System (where the operator is, or the take-off point, and EU class), Operator ID and Self-ID, and message packs.

| `remote_id` entry | What it is |
|---|---|
| `"ble"` | This computer's Bluetooth adapter, through BlueZ (Linux). Any adapter hears Bluetooth 4 Remote ID, which is what most drones send. Bluetooth 5 long range needs an adapter that does extended scanning. |
| `"serial:///dev/ttyACM0"` | An ESP32 (or similar) Remote ID receiver on USB that prints one JSON object per line. Add `@115200` (or another baud rate) if it isn't 115200. |
| `"udp://0.0.0.0:4242"`, `"tcp://host:port"` | Anything sending one record per line or datagram: JSON, or raw Open Drone ID bytes as hex (optionally after the sender's MAC address). |
| `"cot://239.2.3.1:6969"` | Cursor on Target, as DragonSync / WarDragon and TAK servers send drones and their pilots. `cot+tcp://host:port` for a TCP stream. |

picket's own JSON (other receivers' field names, flat or nested, are understood too):

```json
{"id": "1581F5FJD239C00XXXXX", "mac": "60:60:1f:00:11:22", "rssi": -71, "lat": 38.83, "lon": -104.82,
 "alt_m": 1960, "height_m": 85, "speed_ms": 12, "heading": 271, "vspeed_ms": -1,
 "op_lat": 38.831, "op_lon": -104.821, "ua_type": "multirotor", "operator_id": "FIN87astrdge12k8"}
```

On the scope a drone is `◊`, tagged with the end of its serial number over its height above ground and speed. Its operator is `▵` (or `▫` for a take-off point), joined to it by a dotted line. The card gives the drone's serial and maker, operator ID, height, speed, status, signal strength, and how far the operator is from you and from the drone. A drone inside your alert radius gets a `NEAR` alert with its operator's position; flying above 120 m, broadcasting no operator position, or declaring an emergency gets flagged. `m` then `d` hides drones.

Remote ID is public by design and its operator positions are approximate. Treat it as a lead, and mind your local law on what you do with it.

### OSINT

- **Watchlist.** `w` puts the selected contact on it (its ICAO address, MMSI or drone serial) or takes it off. `picket watchlist add RCH* ae04c5 "*KUZNETSOV*"` adds anything: addresses, callsigns, registrations, MMSIs, IMO numbers, ship names and drone serials, with `*` as a wildcard. A watched contact is checked against the whole world's feeds, not just your scope: the first time one turns up with a position you get a `WTCH` alert saying where, and `picket watch` sends a desktop notification. Watched contacts are highlighted like rare ones.
- **Look up.** `O` lists where to look the selected contact up; a number opens one in your browser, `y` copies them all. `y` on its own copies the first link. Opening a link tells that site which contact you're looking at, never where you are.
- **Flags** (`FLAG` in the log, shown on the card): `JUMP` a position further from the last than the contact could have travelled (spoofing, or more often a bad MLAT fix); `GNSS` low position integrity, or GPS lost; `IMO✗` an IMO number that fails its check digit; `MMSI?` an MMSI no real ship carries (a placeholder like 123456789, or the wrong first digit); `RENAMED` a ship whose name changed while tracked; `SOG?` a ship claiming a speed only fast craft make; `>120M` a drone above the usual height limit; `NO-OP` a drone broadcasting no operator position. Flags are prompts to look closer, not findings.
- **Squawks** beyond the emergency codes are explained on the card: 7400 UAV lost link, 7777 air defence intercept (US), 0000, 1277 search and rescue, 4000 military operations, and others.
- **Provenance.** Every card ends with the feeds and receivers that heard the contact (`VIA ADSB.FI+ADSB.LOL+SDR`).
- **Export.** `x` writes everything on the scope, with each contact's recent track and any drone operator, to KML, GeoJSON and CSV in `~/.local/state/picket/exports/`. `picket export --hours 24` does the same for the tracks recorded near you (`--format kml`, `--out DIR`). KML tracks carry timestamps, so Google Earth's time slider replays them.
- **TAK.** Set `cot_out = "udp://239.2.3.1:6969"` and every contact on the scope goes out as a Cursor on Target event every five seconds, drone operators too, to ATAK, WinTAK or iTAK on your network. Affiliation is always "unknown": knowing whose aircraft it is isn't knowing it's friendly. It also works from `picket watch`, which makes a headless TAK feeder.

### In the Omarchy bar

On [Omarchy](https://omarchy.org), picket can sit in the bar at the top of the screen, beside the clock: a radar icon with the number of contacts in range, which turns to the alert colour when something is inside your alert radius or squawking an emergency. Click it and a scope drops down, the way the calendar drops down from the clock, with the map around you, a live sweep, the nearest contacts, the one you've picked, and the latest events. Click a blip or a row to pick it, use the arrow keys to step through them, and Enter (or a right or middle click on the icon) opens the full scope in a terminal.

```sh
picket bar --install     # puts the plugin in ~/.config/omarchy/plugins and picket on the bar
picket bar --uninstall   # takes it off again
```

The icon is fed by `picket bar`, which runs while the widget is on the bar: it follows the same feeds as the scope, keeps the sightings log, and prints a line of JSON every two seconds (contacts as range and bearing from home, never coordinates). aisstream.io takes one connection per key, so while the full scope or `picket watch` is running the bar leaves ships to them. `picket update` refreshes the plugin too, and the bar picks up the new binary on its own. To try it with invented traffic, set the widget's `demo` option: `omarchy bar set gptmadeit.picket demo true --json`.

### Keys

| Key | Does |
|---|---|
| `+` `-` `[` `]`, mouse wheel | zoom in and out |
| arrows, mouse drag | pan (shift pans further); `c` recentres on home |
| `tab` / `shift+tab`, `n` / `N` | next / previous track, nearest first |
| click | select the blip or list row under the mouse |
| `enter` / `f` | centre on the selected track / follow it |
| `esc` | clear the filter, then the selection |
| `g` | go to a new address, place or coordinates |
| `/` | filter tracks by callsign or ship name, type, role, country, registration, operator, MMSI, drone serial, or `AIR` / `SEA` / `UAS` (`K35R`, `HEL`, `NAV`, `GB`…) |
| `a` | enter your aisstream.io key (ships worldwide) |
| `l` | data tags: full, brief, off |
| `m` | map layers: coastlines, borders, states, cities, airfields, US installations, rings, trails, vectors, and aircraft, ships or drones on or off; plus the look (filled land, CRT face, height colours, effects, day/night) |
| `s`, `<` `>` | sweep on or off; slower or faster |
| `o` | open scope: draw the map and traffic past the circle, to the edges of the window |
| `t` | next colour theme |
| `i` | intel: 30 days of sightings, busiest hours, top types, flags and callsigns |
| `r` | replay the last day near you (`space` pause, `←` `→` ±10 min, `<` `>` speed, `r` live) |
| `e` | most notable: the top contacts up now worldwide, and today's top sightings near you |
| `w` | put the selected contact on the watchlist, or take it off |
| `O` / `y` | look the selected contact up (OSINT links; a number opens one) / copy its first link |
| `x` | export what's on the scope to KML, GeoJSON and CSV |
| `b` / `p` / `P` | alert bell / side panel / mask your position (for screenshots) |
| `?` | help, symbol legend and feed health |
| `q` | quit (zoom, theme and layers are saved) |

### Reading the scope

A tag reads `CALLSIGN TYPE` over `ALT ↑↓ SPEED`. Altitude is in hundreds of feet, so `320` is 32,000 ft or FL320. The arrow means climbing or descending, and speed is ground speed in knots. Aircraft symbols: `◆` fighter/attack, `▼` bomber, `◈` tanker, `■` transport, `◉` ISR/AEW/patrol, `╋` helicopter or tiltrotor, `◇` trainer, `▽` drone, `●` utility/VIP, `○` unknown military.

A ship's tag reads `NAME ROLE` over its speed (or `MOR` moored, `ANC` at anchor). Ship symbols: `◪` navy, `◩` coast guard, `◨` naval auxiliary (USNS, RFA…), `◫` other military vessel (AIS type 35). Ships take on the theme's second colour so they stand apart from aircraft.

A civil drone is `◊`, tagged with the end of its serial over its height above ground (metres) and speed; `▵` is its operator and `▫` its take-off point.

`⌂` is you, `⊕` is a military airfield, `▪` a US military installation, `×` marks a contact just lost, and an arrow on the rim (`↗ RCH871 410NM`) points at one of the three nearest contacts outside the scope.

## Settings

Everything you change in the scope is saved to `~/.config/picket/config.toml` (`%APPDATA%\picket` on Windows; set `PICKET_CONFIG_DIR` to put it elsewhere). A few things are only set there:

```toml
alert_radius_nm = 25    # 0 turns proximity alerts off
poll_seconds = 5        # how often the feeds are asked
fps = 20
sweep_seconds = 4.0
cell_aspect = 0.47      # width/height of a terminal cell, if circles look oval
check_updates = true
feeds = ["adsb.fi", "adsb.lol"]
ship_feeds = ["aisstream", "digitraffic"]   # [] turns ships off
aisstream_key = "…"     # or set PICKET_AISSTREAM_KEY
ais_area = "view"       # "world" asks aisstream for everything (more data, says nothing about where you look)
log_radius_nm = 150     # sightings log radius; 0 turns the log off
notable_alerts = true   # RARE alerts for strategic and VIP aircraft
daynight = true         # day/night line and night shading on wide views
effects = true          # ripples, lock-on brackets, lost-contact marks, blip bloom
land_fill = true        # land filled with a faint tint (truecolor terminals)
crt = true              # scope face lit from the centre, faint scanlines
alt_colors = true       # trails coloured by altitude, low warm to high cool
notify = true           # picket watch: desktop notifications (notify-send on Linux, Notification Center on macOS)
watchlist = ["RCH*", "ae04c5"]           # contacts to be told about anywhere in the world
cot_out = "udp://239.2.3.1:6969"         # Cursor on Target to TAK on your network (off unless set)

[sdr]                   # your own receivers; see "Your own receivers"
adsb = []
ais = []
remote_id = []
```

## Where the data comes from, and what stays private

- **Aircraft:** the global military lists published by [adsb.fi](https://adsb.fi) and [adsb.lol](https://adsb.lol), which are run by volunteers who feed them from their own receivers. picket asks for the whole world's military traffic and filters it on your machine, so **your location is never sent to them**.
- **Ships, worldwide:** [aisstream.io](https://aisstream.io)'s live AIS feed. It has to be told which area to send, so picket sends a box made of whole 10-degree squares around the part of the map you're looking at (for example 30–50°N, 90–70°W around Norfolk, Virginia). That's never your position, and with `ais_area = "world"` it's nothing at all.
- **Ships, northern Baltic:** [Digitraffic](https://www.digitraffic.fi/en/marine-traffic/)'s open AIS feed from Fintraffic, fetched as one list for its whole area, and only while you're looking at the Baltic.
- **Your location:** coordinates you type never leave your PC. An address or place name is looked up once on OpenStreetMap's [Nominatim](https://nominatim.org), with [Photon](https://photon.komoot.io) as a fallback. Only the result is kept, in your config file, and the header shows just the town.
- **Sightings log and replay trails:** kept only on your PC, in `~/.local/state/picket/` (readable by you alone). The log stores each contact's closest range and bearing from you, and drops entries after 30 days. For the replay, the paths flown within 150 NM of you are kept for 7 days. Those are the aircraft's and ships' positions, never yours, but they do show your area, so don't share the files if that matters to you.
- **Your own receivers** are read on your machine and nothing they hear is sent anywhere, except to TAK on your own network when you set `cot_out` (multicast goes out with a TTL of 1, so it stays on your LAN).
- **Exports** (`x`, `picket export`) are written only to your PC, readable by you alone. They hold positions near you, so think before sharing them.
- **Maps:** [Natural Earth](https://www.naturalearthdata.com) (public domain), built into the program. Military airfields come from [OurAirports](https://ourairports.com) (public domain), picked out by name. US installations come from the Department of Defense's MIRTA dataset as published by the Bureau of Transportation Statistics ([NTAD Military Bases](https://geodata.bts.gov/datasets/usdot::military-bases), public domain).

**What it can't see:** a drone without Remote ID (older or home-built ones, and anything flown by someone who doesn't want to be seen) is invisible to picket, and picket doesn't decode DJI's proprietary DroneID. picket shows only aircraft that transmit ADS-B or Mode S and that the community databases flag as military. Plenty of military aircraft fly with transponders off, or aren't flagged, so an empty scope doesn't mean an empty sky. Over the US, military aircraft broadcasting at all are often few: at night or on a holiday there can be none, while Europe has a hundred. Warships often switch AIS off, and AIS coverage at sea depends on receivers within reach, so ships come and go. Coverage depends on volunteers' receivers near you, and positions can lag by a few seconds. It's a hobby tool, not for navigation or anything that matters.

## Build from source

```sh
cargo build --release
./target/release/picket demo
```

`tools/build_map.py` rebuilds `assets/world.bin.gz` from Natural Earth, OurAirports and the NTAD installations list. It downloads them into `map-src/` the first time.

## Credits

Built with [ratatui](https://ratatui.rs), crossterm, ureq, rustls and zbus. Remote ID decoding follows ASTM F3411 as documented by the [OpenDroneID](https://github.com/opendroneid) project; AIS decoding follows Eric Raymond's [AIVDM/AIVDO protocol notes](https://gpsd.gitlab.io/gpsd/AIVDM.html) for gpsd, whose sample sentences picket's tests use. Thanks to the adsb.fi and adsb.lol communities, aisstream.io, Natural Earth, OurAirports and OpenStreetMap. Baltic ship data: © Fintraffic / [digitraffic.fi](https://www.digitraffic.fi/en/), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

MIT licensed.
