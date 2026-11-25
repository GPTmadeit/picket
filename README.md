# picket

An old-school radar scope for your terminal that shows the military aircraft flying around you.

Give it an address or coordinates and it draws a plan-position indicator in braille dots: a rotating sweep with phosphor afterglow, range rings and a bearing scale, coastlines, country borders and state lines. Military traffic lights up as the beam passes over it, with tags, history trails and velocity leaders. It's named after the radar pickets: the ships and aircraft that stood out ahead of a fleet to watch the sky.

![picket in the Omarchy Matrix theme](docs/scope.png)

## What it does

- **Live military traffic** from two free community ADS-B networks, [adsb.fi](https://adsb.fi) and [adsb.lol](https://adsb.lol), fused into one picture. When both see the same aircraft, the fresher position wins.
- **A proper scope.** The sweep paints targets as it passes and they fade until the next turn. History dots show where each aircraft has been, and leaders show where it will be in a few minutes. Every aircraft gets a role symbol: fighter, tanker, transport, ISR, helicopter, trainer, drone and so on.
- **Maps:** coastlines and lakes, country borders, and dashed state and province lines (from Natural Earth). Cities and about 1,500 military airfields are labelled as you zoom in. Finer boundaries, such as English counties, only appear once you're close enough for them to be useful.
- **Zoom** from 2 NM out to 5,000 NM with smooth easing. **Pan** with the arrow keys or by dragging. **Follow** a track to keep it centred.
- **A track card** for the selected aircraft. It shows callsign, type, registration, country of registration, operator, altitude and climb, selected altitude, speed and Mach, squawk, data source and age, range and bearing from you, closest point of approach, position in lat/lon and MGRS, and an altitude profile.
- **Alerts** when traffic comes inside your alert radius (25 NM by default) or squawks 7500, 7600 or 7700. Each one gets a banner, an entry in the log and, if you want, the terminal bell.
- **Themes:** green phosphor, amber, sonar blue and red night-ops. **omarchy** uses your current [Omarchy](https://omarchy.org) desktop theme and follows it live when you switch themes.
- **Light on resources:** about 4% of one core at 20 fps on an old Xeon, with fewer redraws when nothing is moving.

| | |
|---|---|
| ![night-ops theme with an emergency squawk](docs/alert.png) | ![amber theme, open scope](docs/amber.png) |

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
```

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
| `/` | filter tracks by callsign, type, role, country, registration or operator (`K35R`, `HEL`, `GB`…) |
| `l` | data tags: full, brief, off |
| `m` | map layers: coastlines, borders, states, cities, airfields, rings, trails, vectors |
| `s`, `<` `>` | sweep on or off; slower or faster |
| `o` | open scope: draw the map and traffic past the circle, to the edges of the window |
| `t` | next colour theme |
| `b` / `p` / `P` | alert bell / side panel / mask your position (for screenshots) |
| `?` | help, symbol legend and feed health |
| `q` | quit (zoom, theme and layers are saved) |

### Reading the scope

A tag reads `CALLSIGN TYPE` over `ALT ↑↓ SPEED`. Altitude is in hundreds of feet, so `320` is 32,000 ft or FL320. The arrow means climbing or descending, and speed is ground speed in knots. Symbols: `◆` fighter/attack, `▼` bomber, `◈` tanker, `■` transport, `◉` ISR/AEW/patrol, `╋` helicopter or tiltrotor, `◇` trainer, `▽` drone, `●` utility/VIP, `○` unknown military. `⌂` is you and `⊕` is a military airfield.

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
```

## Where the data comes from, and what stays private

- **Aircraft:** the global military lists published by [adsb.fi](https://adsb.fi) and [adsb.lol](https://adsb.lol), which are run by volunteers who feed them from their own receivers. picket asks for the whole world's military traffic and filters it on your machine, so **your location is never sent to them**.
- **Your location:** coordinates you type never leave your PC. An address or place name is looked up once on OpenStreetMap's [Nominatim](https://nominatim.org), with [Photon](https://photon.komoot.io) as a fallback. Only the result is kept, in your config file, and the header shows just the town.
- **Maps:** [Natural Earth](https://www.naturalearthdata.com) (public domain), built into the program. Military airfields come from [OurAirports](https://ourairports.com) (public domain), picked out by name.

**What it can't see:** picket shows only aircraft that transmit ADS-B or Mode S and that the community databases flag as military. Plenty of military aircraft fly with transponders off, or aren't flagged, so an empty scope doesn't mean an empty sky. Coverage depends on volunteers' receivers near you, and positions can lag by a few seconds. It's a hobby tool, not for navigation or anything that matters.

## Build from source

```sh
cargo build --release
./target/release/picket demo
```

`tools/build_map.py` rebuilds `assets/world.bin.gz` from Natural Earth and OurAirports. It downloads them into `map-src/` the first time.

## Credits

Built with [ratatui](https://ratatui.rs), crossterm and ureq. Thanks to the adsb.fi and adsb.lol communities, Natural Earth, OurAirports and OpenStreetMap.

MIT licensed.
