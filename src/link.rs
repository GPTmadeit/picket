//! Connections to your own receivers: where they are (written as a URL in the config) and a
//! thread per connection that hands every line, datagram or CoT event to a callback,
//! reconnecting when the link drops.
//!
//! - `http://host:port/path` a JSON file to poll (readsb, dump1090-fa, tar1090)
//! - `sbs://host:port` BaseStation / SBS-1 text over TCP (port 30003)
//! - `tcp://host:port` lines over TCP (we connect)
//! - `udp://0.0.0.0:port` datagrams sent to us; a multicast group address joins it
//! - `serial:///dev/ttyACM0` or `serial:///dev/ttyUSB0@115200` a receiver on a serial port
//! - `cot://239.2.3.1:6969` Cursor on Target over UDP (multicast or not); `cot+tcp://` for TCP
//! - `ble` this computer's Bluetooth (Linux, BlueZ)

use anyhow::{Context, Result, bail};
use std::io::{BufRead, BufReader, Read};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Endpoint {
    Http(String),
    Sbs(String),
    Tcp(String),
    Udp(SocketAddr),
    Serial(PathBuf, u32),
    Cot(SocketAddr),
    CotTcp(String),
    Ble,
}

impl Endpoint {
    pub fn parse(s: &str) -> Result<Endpoint> {
        let s = s.trim();
        if s.eq_ignore_ascii_case("ble") || s.eq_ignore_ascii_case("bluetooth") {
            return Ok(Endpoint::Ble);
        }
        let Some((scheme, rest)) = s.split_once("://") else { bail!("{s:?}: write it as a URL, like udp://0.0.0.0:10110 or http://127.0.0.1:8080/data/aircraft.json") };
        let hostport = |r: &str| -> Result<String> {
            let hp = r.split('/').next().unwrap_or("");
            if hp.rsplit_once(':').is_none_or(|(_, p)| p.parse::<u16>().is_err()) {
                bail!("{s:?} needs a port, like {scheme}://127.0.0.1:30003");
            }
            Ok(hp.to_string())
        };
        let sock = |r: &str| -> Result<SocketAddr> {
            let hp = hostport(r)?;
            hp.to_socket_addrs().ok().and_then(|mut a| a.next()).with_context(|| format!("{s:?}: can't read the address"))
        };
        Ok(match scheme.to_ascii_lowercase().as_str() {
            "http" | "https" => Endpoint::Http(s.to_string()),
            "sbs" | "basestation" => Endpoint::Sbs(hostport(rest)?),
            "tcp" => Endpoint::Tcp(hostport(rest)?),
            "udp" => Endpoint::Udp(sock(rest)?),
            "cot" | "cot+udp" => Endpoint::Cot(sock(rest)?),
            "cot+tcp" => Endpoint::CotTcp(hostport(rest)?),
            "serial" => {
                let (path, baud) = match rest.rsplit_once('@') {
                    Some((p, b)) => (p, b.parse::<u32>().with_context(|| format!("{s:?}: the baud rate after @ isn't a number"))?),
                    None => (rest, 115_200),
                };
                if path.is_empty() {
                    bail!("{s:?}: say which port, like serial:///dev/ttyACM0");
                }
                Endpoint::Serial(PathBuf::from(path), baud)
            }
            _ => bail!("{s:?}: unknown kind {scheme:?} (http, sbs, tcp, udp, serial, cot, cot+tcp or ble)"),
        })
    }

    /// A short name for the status lines.
    pub fn label(&self) -> String {
        match self {
            Endpoint::Http(u) => u.split("://").nth(1).unwrap_or(u).split('/').next().unwrap_or("").to_string(),
            Endpoint::Sbs(h) => format!("sbs {h}"),
            Endpoint::Tcp(h) => format!("tcp {h}"),
            Endpoint::Udp(a) => format!("udp :{}", a.port()),
            Endpoint::Serial(p, _) => p.display().to_string(),
            Endpoint::Cot(a) => format!("cot {a}"),
            Endpoint::CotTcp(h) => format!("cot {h}"),
            Endpoint::Ble => "bluetooth".into(),
        }
    }
}

/// How a link is doing, shared with whoever reports on it.
#[derive(Clone, Debug, Default)]
pub struct LinkState {
    pub label: String,
    pub up: bool,
    pub error: Option<String>,
    pub records: u64,
    pub last: Option<f64>,
}

pub type State = Arc<Mutex<LinkState>>;

fn set(st: &State, f: impl FnOnce(&mut LinkState)) {
    if let Ok(mut s) = st.lock() {
        f(&mut s);
    }
}

/// How a stream is cut into records.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Framing {
    Lines,
    /// Cursor on Target: one `<event>…</event>` at a time, however the lines fall.
    CotEvents,
}

fn short(e: &std::io::Error) -> String {
    e.to_string().chars().take(60).collect()
}

/// Splits a stream into records and passes each on. Returns when the stream ends.
fn pump(r: impl Read, framing: Framing, stop: &AtomicBool, st: &State, on: &mut dyn FnMut(&str)) -> std::io::Result<()> {
    let mut r = BufReader::new(r);
    let mut line = Vec::new();
    let mut cot = String::new();
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        line.clear();
        match r.read_until(b'\n', &mut line) {
            Ok(0) => return Err(std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "closed")),
            Ok(_) => {}
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => continue,
            Err(e) => return Err(e),
        }
        let text = String::from_utf8_lossy(&line);
        match framing {
            Framing::Lines => {
                let t = text.trim();
                if !t.is_empty() {
                    set(st, |s| {
                        s.records += 1;
                        s.last = Some(crate::now());
                    });
                    on(t);
                }
            }
            Framing::CotEvents => {
                cot.push_str(&text);
                while let Some(end) = cot.find("</event>") {
                    let chunk: String = cot.drain(..end + 8).collect();
                    // Anything before the last opening tag is a broken or self-closed event.
                    let ev = chunk.rfind("<event").map(|i| &chunk[i..]).unwrap_or(&chunk);
                    set(st, |s| {
                        s.records += 1;
                        s.last = Some(crate::now());
                    });
                    on(ev.trim());
                }
                if cot.len() > 1 << 20 {
                    cot.clear();
                }
            }
        }
    }
}

fn udp_socket(addr: SocketAddr) -> std::io::Result<UdpSocket> {
    let ip = addr.ip();
    let sock = if ip.is_multicast() {
        let s = UdpSocket::bind(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), addr.port()))?;
        if let std::net::IpAddr::V4(g) = ip {
            s.join_multicast_v4(&g, &Ipv4Addr::UNSPECIFIED)?;
        }
        s
    } else {
        UdpSocket::bind(addr)?
    };
    sock.set_read_timeout(Some(Duration::from_millis(500)))?;
    Ok(sock)
}

#[cfg(unix)]
fn open_serial(path: &std::path::Path, baud: u32) -> std::io::Result<std::fs::File> {
    use std::os::unix::io::AsRawFd;
    let f = std::fs::OpenOptions::new().read(true).write(true).open(path)?;
    // Linux wants its B* constants; the BSDs and macOS take the rate itself.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let speed = match baud {
        9600 => libc::B9600,
        19200 => libc::B19200,
        38400 => libc::B38400,
        57600 => libc::B57600,
        230400 => libc::B230400,
        460800 => libc::B460800,
        921600 => libc::B921600,
        _ => libc::B115200,
    };
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let speed = baud as libc::speed_t;
    // SAFETY: tcgetattr/tcsetattr on a file descriptor we own, with a zeroed struct they fill in.
    unsafe {
        let fd = f.as_raw_fd();
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) == 0 {
            libc::cfmakeraw(&mut t);
            libc::cfsetispeed(&mut t, speed);
            libc::cfsetospeed(&mut t, speed);
            t.c_cflag |= libc::CLOCAL | libc::CREAD;
            t.c_cc[libc::VMIN] = 0;
            t.c_cc[libc::VTIME] = 5;
            libc::tcsetattr(fd, libc::TCSANOW, &t);
        }
    }
    Ok(f)
}

#[cfg(not(unix))]
fn open_serial(path: &std::path::Path, _baud: u32) -> std::io::Result<std::fs::File> {
    // Windows: COM ports open as files; set the speed with `mode` first.
    std::fs::OpenOptions::new().read(true).write(true).open(path)
}

/// Starts a thread reading `ep` until `stop`, calling `on` with each record. HTTP and
/// Bluetooth aren't streams and are handled by their own modules.
pub fn spawn(name: &str, ep: Endpoint, framing: Framing, stop: Arc<AtomicBool>, mut on: impl FnMut(&str) + Send + 'static) -> State {
    let st: State = Arc::new(Mutex::new(LinkState { label: ep.label(), ..Default::default() }));
    let state = st.clone();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            let mut fails = 0u32;
            while !stop.load(Ordering::Relaxed) {
                let started = Instant::now();
                let r: std::io::Result<()> = match &ep {
                    Endpoint::Udp(a) | Endpoint::Cot(a) => udp_socket(*a).and_then(|s| {
                        set(&state, |x| {
                            x.up = true;
                            x.error = None;
                        });
                        let mut buf = vec![0u8; 65536];
                        while !stop.load(Ordering::Relaxed) {
                            match s.recv_from(&mut buf) {
                                Ok((n, _)) => {
                                    let text = String::from_utf8_lossy(&buf[..n]);
                                    let recs: Vec<&str> = if matches!(ep, Endpoint::Cot(_)) || framing == Framing::CotEvents { vec![text.trim()] } else { text.lines().map(str::trim).filter(|l| !l.is_empty()).collect() };
                                    for rec in recs {
                                        set(&state, |x| {
                                            x.records += 1;
                                            x.last = Some(crate::now());
                                        });
                                        on(rec);
                                    }
                                }
                                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                                Err(e) => return Err(e),
                            }
                        }
                        Ok(())
                    }),
                    Endpoint::Sbs(h) | Endpoint::Tcp(h) | Endpoint::CotTcp(h) => {
                        let addr = h.to_socket_addrs().ok().and_then(|mut a| a.next());
                        match addr {
                            None => Err(std::io::Error::other(format!("can't resolve {h}"))),
                            Some(a) => TcpStream::connect_timeout(&a, Duration::from_secs(5)).and_then(|s| {
                                s.set_read_timeout(Some(Duration::from_millis(500)))?;
                                set(&state, |x| {
                                    x.up = true;
                                    x.error = None;
                                });
                                let fr = if matches!(ep, Endpoint::CotTcp(_)) { Framing::CotEvents } else { framing };
                                pump(s, fr, &stop, &state, &mut on)
                            }),
                        }
                    }
                    Endpoint::Serial(p, baud) => open_serial(p, *baud).and_then(|f| {
                        set(&state, |x| {
                            x.up = true;
                            x.error = None;
                        });
                        pump(f, framing, &stop, &state, &mut on)
                    }),
                    Endpoint::Http(_) | Endpoint::Ble => return,
                };
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if started.elapsed() > Duration::from_secs(30) {
                    fails = 0;
                }
                fails = (fails + 1).min(5);
                let why = match &r {
                    Err(e) => short(e),
                    Ok(()) => "closed".into(),
                };
                set(&state, |x| {
                    x.up = false;
                    x.error = Some(why);
                });
                // 2, 4, 8, 16, 30 s.
                let wait = Duration::from_secs((1u64 << fails).min(30));
                let until = Instant::now() + wait;
                while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        })
        .expect("spawning a receiver thread");
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints_parse() {
        assert_eq!(Endpoint::parse("ble").unwrap(), Endpoint::Ble);
        assert_eq!(Endpoint::parse("sbs://127.0.0.1:30003").unwrap(), Endpoint::Sbs("127.0.0.1:30003".into()));
        assert!(matches!(Endpoint::parse("udp://0.0.0.0:10110").unwrap(), Endpoint::Udp(a) if a.port() == 10110));
        assert!(matches!(Endpoint::parse("cot://239.2.3.1:6969").unwrap(), Endpoint::Cot(a) if a.ip().is_multicast()));
        assert_eq!(Endpoint::parse("serial:///dev/ttyUSB0@9600").unwrap(), Endpoint::Serial("/dev/ttyUSB0".into(), 9600));
        assert_eq!(Endpoint::parse("serial:///dev/ttyACM0").unwrap(), Endpoint::Serial("/dev/ttyACM0".into(), 115_200));
        assert!(matches!(Endpoint::parse("http://127.0.0.1:8080/data/aircraft.json").unwrap(), Endpoint::Http(_)));
        assert!(Endpoint::parse("tcp://host").is_err(), "no port");
        assert!(Endpoint::parse("127.0.0.1:30003").is_err(), "no scheme");
        assert!(Endpoint::parse("gopher://x:1").is_err());
    }

    #[test]
    fn udp_datagrams_become_records() {
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::channel();
        let port = UdpSocket::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let st = spawn("t", Endpoint::Udp(format!("127.0.0.1:{port}").parse().unwrap()), Framing::Lines, stop.clone(), move |l| {
            let _ = tx.send(l.to_string());
        });
        let out = UdpSocket::bind("127.0.0.1:0").unwrap();
        let t0 = Instant::now();
        let mut got = vec![];
        while got.len() < 2 && t0.elapsed() < Duration::from_secs(5) {
            out.send_to(b"one\ntwo\n", ("127.0.0.1", port)).unwrap();
            while let Ok(l) = rx.recv_timeout(Duration::from_millis(200)) {
                got.push(l);
            }
        }
        stop.store(true, Ordering::Relaxed);
        assert!(got.starts_with(&["one".to_string(), "two".to_string()]), "{got:?}");
        assert!(st.lock().unwrap().records >= 2);
    }

    #[test]
    fn cot_events_are_cut_out_of_a_stream() {
        let stop = AtomicBool::new(false);
        let st: State = Default::default();
        let mut got = vec![];
        let data = "<?xml version=\"1.0\"?><event uid=\"a\">\n<point lat=\"1\"/></event><event uid=\"b\"><point/>\n</event>\n";
        let _ = pump(data.as_bytes(), Framing::CotEvents, &stop, &st, &mut |e| got.push(e.to_string()));
        assert_eq!(got.len(), 2);
        assert!(got[1].starts_with("<event uid=\"b\""));
    }
}
