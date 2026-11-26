//! A small WebSocket client (RFC 6455) with per-message compression (RFC 7692): just enough to
//! read aisstream.io's feed. It connects over TLS, sends text, and reads whole messages. Reads
//! give up after a short timeout so the caller can check its stop flag between them.

use anyhow::{Context, Result, bail};
use flate2::{Decompress, FlushDecompress};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::Duration;

/// Larger messages are refused rather than buffered.
const MAX_MESSAGE: usize = 8 << 20;

trait Io: Read + Write + Send {}
impl<T: Read + Write + Send> Io for T {}

#[derive(Debug, PartialEq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
}

impl Message {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Message::Text(s) => Some(s),
            Message::Binary(b) => std::str::from_utf8(b).ok(),
        }
    }
}

struct Partial {
    opcode: u8,
    compressed: bool,
    data: Vec<u8>,
}

/// Decompression state for permessage-deflate.
struct Inflate {
    d: Decompress,
    /// The server starts every message with a fresh window.
    reset_each: bool,
}

pub struct Client {
    io: Box<dyn Io>,
    tcp: TcpStream,
    rx: Vec<u8>,
    inflate: Option<Inflate>,
    partial: Option<Partial>,
    rng: u64,
    closed: bool,
}

struct Url {
    tls: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_url(url: &str) -> Result<Url> {
    let (tls, rest) = if let Some(r) = url.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (false, r)
    } else {
        bail!("not a ws:// or wss:// address: {url}");
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h, p.parse().context("bad port")?),
        _ => (authority, if tls { 443 } else { 80 }),
    };
    if host.is_empty() {
        bail!("no host in {url}");
    }
    Ok(Url { tls, host: host.to_string(), port, path: path.to_string() })
}

pub fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn seed() -> u64 {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
    let here = &t as *const u64 as u64;
    (t ^ here.rotate_left(29) ^ (std::process::id() as u64) << 40) | 1
}

fn tls_config() -> Result<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .context("setting up TLS")?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(cfg))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// How long the TLS handshake and the upgrade reply may each take.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(60);

impl Client {
    /// Connects and upgrades. `read_timeout` is how long `read` waits before returning `None`.
    pub fn connect(url: &str, user_agent: &str, read_timeout: Duration) -> Result<Client> {
        let u = parse_url(url)?;
        let addrs: Vec<_> = (u.host.as_str(), u.port).to_socket_addrs().with_context(|| format!("looking up {}", u.host))?.collect();
        let mut last_err = None;
        let mut tcp = None;
        for a in addrs {
            match TcpStream::connect_timeout(&a, Duration::from_secs(10)) {
                Ok(s) => {
                    tcp = Some(s);
                    break;
                }
                Err(e) => last_err = Some(e),
            }
        }
        let tcp = match (tcp, last_err) {
            (Some(t), _) => t,
            (None, Some(e)) => return Err(e).with_context(|| format!("connecting to {}", u.host)),
            (None, None) => bail!("{} has no addresses", u.host),
        };
        tcp.set_nodelay(true).ok();
        // A healthy server answers the upgrade in well under a second, but aisstream.io has been
        // taking 10 to 30 seconds when busy (Nov 2026), so give it a good while.
        tcp.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
        tcp.set_write_timeout(Some(HANDSHAKE_TIMEOUT))?;
        let handle = tcp.try_clone()?;
        let mut io: Box<dyn Io> = if u.tls {
            let name = rustls::pki_types::ServerName::try_from(u.host.clone()).context("bad host name")?;
            let conn = rustls::ClientConnection::new(tls_config()?, name).context("starting TLS")?;
            Box::new(rustls::StreamOwned::new(conn, tcp))
        } else {
            Box::new(tcp)
        };
        let mut rng = seed();
        let mut key = [0u8; 16];
        for b in key.iter_mut() {
            *b = xorshift(&mut rng) as u8;
        }
        let host_hdr = if (u.tls && u.port == 443) || (!u.tls && u.port == 80) { u.host.clone() } else { format!("{}:{}", u.host, u.port) };
        let req = format!(
            "GET {} HTTP/1.1\r\nHost: {host_hdr}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Extensions: permessage-deflate\r\nUser-Agent: {user_agent}\r\n\r\n",
            u.path,
            base64(&key)
        );
        io.write_all(req.as_bytes()).context("sending the upgrade request")?;
        io.flush()?;
        let mut buf = Vec::with_capacity(2048);
        let end = loop {
            if let Some(i) = find(&buf, b"\r\n\r\n") {
                break i + 4;
            }
            if buf.len() > 32 * 1024 {
                bail!("the server's reply has no end");
            }
            let mut chunk = [0u8; 4096];
            let n = io.read(&mut chunk).context("reading the upgrade reply")?;
            if n == 0 {
                bail!("the server hung up during the upgrade");
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let head = String::from_utf8_lossy(&buf[..end]).to_string();
        let status = head.lines().next().unwrap_or_default().to_string();
        if status.split_whitespace().nth(1) != Some("101") {
            bail!("upgrade refused: {}", status.trim());
        }
        let mut inflate = None;
        for line in head.lines().skip(1) {
            let Some((k, v)) = line.split_once(':') else { continue };
            if k.trim().eq_ignore_ascii_case("sec-websocket-extensions") {
                let v = v.to_ascii_lowercase();
                if v.contains("permessage-deflate") {
                    inflate = Some(Inflate { d: Decompress::new(false), reset_each: v.contains("server_no_context_takeover") });
                }
            }
        }
        handle.set_read_timeout(Some(read_timeout.max(Duration::from_millis(10))))?;
        Ok(Client { io, tcp: handle, rx: buf[end..].to_vec(), inflate, partial: None, rng, closed: false })
    }

    pub fn compressed(&self) -> bool {
        self.inflate.is_some()
    }

    pub fn send_text(&mut self, s: &str) -> Result<()> {
        self.send_frame(0x1, s.as_bytes())
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<()> {
        let mask = (xorshift(&mut self.rng) as u32).to_be_bytes();
        let f = client_frame(opcode, payload, mask);
        // A write can't be allowed to stop half way, so it gets its own, longer timeout.
        self.io.write_all(&f).context("sending to the server")?;
        self.io.flush()?;
        Ok(())
    }

    /// The next whole message, or `None` if none arrived before the read timeout.
    pub fn read(&mut self) -> Result<Option<Message>> {
        loop {
            if let Some(m) = self.parse()? {
                return Ok(Some(m));
            }
            if self.closed {
                bail!("connection closed");
            }
            let mut chunk = [0u8; 32 * 1024];
            match self.io.read(&mut chunk) {
                Ok(0) => {
                    self.closed = true;
                    bail!("the server closed the connection");
                }
                Ok(n) => self.rx.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(None),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => {
                    self.closed = true;
                    return Err(e).context("reading from the server");
                }
            }
        }
    }

    /// Takes whole frames off the buffer, answering pings, until a message is complete.
    fn parse(&mut self) -> Result<Option<Message>> {
        loop {
            let Some(h) = frame_header(&self.rx)? else { return Ok(None) };
            if self.rx.len() < h.header_len + h.len {
                return Ok(None);
            }
            let mut payload = self.rx[h.header_len..h.header_len + h.len].to_vec();
            self.rx.drain(..h.header_len + h.len);
            if let Some(m) = h.mask {
                for (i, b) in payload.iter_mut().enumerate() {
                    *b ^= m[i % 4];
                }
            }
            match h.opcode {
                0x8 => {
                    self.closed = true;
                    let code = (payload.len() >= 2).then(|| u16::from_be_bytes([payload[0], payload[1]]));
                    let reason = if payload.len() > 2 { String::from_utf8_lossy(&payload[2..]).trim().to_string() } else { String::new() };
                    let _ = self.send_frame(0x8, &payload[..payload.len().min(2)]);
                    match (code, reason.is_empty()) {
                        (Some(c), false) => bail!("the server closed the connection ({c}: {reason})"),
                        (Some(c), true) => bail!("the server closed the connection ({c})"),
                        _ => bail!("the server closed the connection"),
                    }
                }
                0x9 => self.send_frame(0xA, &payload)?,
                0xA => {}
                0x1 | 0x2 => {
                    if self.partial.is_some() {
                        bail!("the server started a message inside another");
                    }
                    if h.fin {
                        return self.finish(h.opcode, h.rsv1, payload).map(Some);
                    }
                    self.partial = Some(Partial { opcode: h.opcode, compressed: h.rsv1, data: payload });
                }
                0x0 => {
                    let Some(p) = self.partial.as_mut() else { bail!("a continuation frame with nothing to continue") };
                    p.data.extend_from_slice(&payload);
                    if p.data.len() > MAX_MESSAGE {
                        bail!("a message over {} MB", MAX_MESSAGE >> 20);
                    }
                    if h.fin {
                        let p = self.partial.take().expect("checked above");
                        return self.finish(p.opcode, p.compressed, p.data).map(Some);
                    }
                }
                op => bail!("unknown frame type {op}"),
            }
        }
    }

    fn finish(&mut self, opcode: u8, compressed: bool, data: Vec<u8>) -> Result<Message> {
        let data = if compressed {
            let Some(inf) = self.inflate.as_mut() else { bail!("a compressed message without compression agreed") };
            let out = inflate(&mut inf.d, &data)?;
            if inf.reset_each {
                inf.d.reset(false);
            }
            out
        } else {
            data
        };
        Ok(if opcode == 0x1 { Message::Text(String::from_utf8(data).context("text message that isn't UTF-8")?) } else { Message::Binary(data) })
    }

    pub fn close(mut self) {
        if !self.closed {
            let _ = self.send_frame(0x8, &1000u16.to_be_bytes());
        }
        let _ = self.tcp.shutdown(std::net::Shutdown::Both);
    }
}

fn xorshift(s: &mut u64) -> u64 {
    *s ^= *s << 13;
    *s ^= *s >> 7;
    *s ^= *s << 17;
    s.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

/// A masked frame, as a client must send it.
fn client_frame(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let n = payload.len();
    let mut f = Vec::with_capacity(n + 14);
    f.push(0x80 | opcode);
    if n < 126 {
        f.push(0x80 | n as u8);
    } else if n <= u16::MAX as usize {
        f.push(0x80 | 126);
        f.extend_from_slice(&(n as u16).to_be_bytes());
    } else {
        f.push(0x80 | 127);
        f.extend_from_slice(&(n as u64).to_be_bytes());
    }
    f.extend_from_slice(&mask);
    f.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    f
}

struct Header {
    fin: bool,
    rsv1: bool,
    opcode: u8,
    mask: Option<[u8; 4]>,
    header_len: usize,
    len: usize,
}

/// Reads a frame header if the whole of it has arrived.
fn frame_header(b: &[u8]) -> Result<Option<Header>> {
    if b.len() < 2 {
        return Ok(None);
    }
    let fin = b[0] & 0x80 != 0;
    let rsv1 = b[0] & 0x40 != 0;
    let opcode = b[0] & 0x0F;
    let masked = b[1] & 0x80 != 0;
    let (len, mut at) = match b[1] & 0x7F {
        126 => {
            if b.len() < 4 {
                return Ok(None);
            }
            (u16::from_be_bytes([b[2], b[3]]) as u64, 4)
        }
        127 => {
            if b.len() < 10 {
                return Ok(None);
            }
            (u64::from_be_bytes(b[2..10].try_into().expect("8 bytes")), 10)
        }
        n => (n as u64, 2),
    };
    if len > MAX_MESSAGE as u64 {
        bail!("a frame over {} MB", MAX_MESSAGE >> 20);
    }
    if opcode >= 0x8 && (!fin || len > 125) {
        bail!("a malformed control frame");
    }
    let mask = if masked {
        if b.len() < at + 4 {
            return Ok(None);
        }
        let m = [b[at], b[at + 1], b[at + 2], b[at + 3]];
        at += 4;
        Some(m)
    } else {
        None
    };
    Ok(Some(Header { fin, rsv1, opcode, mask, header_len: at, len: len as usize }))
}

/// Inflates one permessage-deflate message (raw deflate, with the flush marker put back).
fn inflate(d: &mut Decompress, data: &[u8]) -> Result<Vec<u8>> {
    let mut input = Vec::with_capacity(data.len() + 4);
    input.extend_from_slice(data);
    input.extend_from_slice(&[0, 0, 0xFF, 0xFF]);
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 4 + 1024);
    let mut pos = 0;
    loop {
        if out.len() == out.capacity() {
            out.reserve(out.capacity().max(4096));
        }
        let (in0, out0) = (d.total_in(), d.total_out());
        d.decompress_vec(&input[pos..], &mut out, FlushDecompress::Sync).context("inflating a message")?;
        let used = (d.total_in() - in0) as usize;
        let made = (d.total_out() - out0) as usize;
        pos += used;
        if out.len() > MAX_MESSAGE {
            bail!("a message over {} MB once inflated", MAX_MESSAGE >> 20);
        }
        let room_left = out.len() < out.capacity();
        if (pos >= input.len() && room_left) || (used == 0 && made == 0 && room_left) {
            break;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compress, Compression, FlushCompress};

    #[test]
    fn base64_matches_the_rfc_examples() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn urls() {
        let u = parse_url("wss://stream.aisstream.io/v0/stream").unwrap();
        assert!(u.tls);
        assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("stream.aisstream.io", 443, "/v0/stream"));
        let u = parse_url("ws://127.0.0.1:8765").unwrap();
        assert!(!u.tls);
        assert_eq!((u.host.as_str(), u.port, u.path.as_str()), ("127.0.0.1", 8765, "/"));
        assert!(parse_url("https://example.com").is_err());
    }

    #[test]
    fn client_frames_are_masked_and_sized() {
        let f = client_frame(0x1, b"hi", [1, 2, 3, 4]);
        assert_eq!(f, vec![0x81, 0x82, 1, 2, 3, 4, b'h' ^ 1, b'i' ^ 2]);
        let big = vec![0u8; 300];
        let f = client_frame(0x2, &big, [0; 4]);
        assert_eq!(&f[..4], &[0x82, 0x80 | 126, 0x01, 0x2C]);
        assert_eq!(f.len(), 4 + 4 + 300);
        let h = frame_header(&f).unwrap().unwrap();
        assert_eq!((h.opcode, h.len, h.header_len, h.mask.is_some()), (2, 300, 8, true));
    }

    #[test]
    fn headers_wait_for_all_their_bytes() {
        assert!(frame_header(&[0x81]).unwrap().is_none());
        assert!(frame_header(&[0x81, 126, 0]).unwrap().is_none());
        assert!(frame_header(&[0x89, 0x7E, 0x00, 0xFF]).is_err(), "control frames are short");
        assert!(frame_header(&[0x09, 0x01]).is_err(), "and never fragmented");
        let h = frame_header(&[0x01, 0x03]).unwrap().unwrap();
        assert!(!h.fin);
    }

    /// Compresses like a permessage-deflate server: raw deflate, sync flush, trailer cut off.
    fn deflate_msg(c: &mut Compress, s: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(s.len() + 64);
        c.compress_vec(s, &mut out, FlushCompress::Sync).unwrap();
        assert!(out.ends_with(&[0, 0, 0xFF, 0xFF]));
        out.truncate(out.len() - 4);
        out
    }

    /// A client with `bytes` already received, plus the server's end of its socket (keep it
    /// alive: the client writes pongs to it).
    fn client_over(bytes: Vec<u8>, inflate: Option<Inflate>) -> (Client, TcpStream) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let io: Box<dyn Io> = Box::new(tcp.try_clone().unwrap());
        (Client { io, tcp, rx: bytes, inflate, partial: None, rng: 7, closed: false }, server)
    }

    fn server_frame(first: u8, payload: &[u8]) -> Vec<u8> {
        let mut f = vec![first];
        if payload.len() < 126 {
            f.push(payload.len() as u8);
        } else if payload.len() <= u16::MAX as usize {
            f.push(126);
            f.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            f.push(127);
            f.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        f.extend_from_slice(payload);
        f
    }

    #[test]
    fn compressed_messages_inflate_with_and_without_context_takeover() {
        for reset_each in [false, true] {
            let mut c = Compress::new(Compression::default(), false);
            let a = br#"{"MessageType":"PositionReport","MetaData":{"MMSI":366999999,"ShipName":"USCGC SENTINEL"}}"#;
            let b = br#"{"MessageType":"PositionReport","MetaData":{"MMSI":366999998,"ShipName":"USNS EXAMPLE"}}"#;
            let fa = deflate_msg(&mut c, a);
            if reset_each {
                c.reset();
            }
            let fb = deflate_msg(&mut c, b);
            let mut bytes = server_frame(0xC2, &fa); // FIN, RSV1, binary
            // The second message split over two frames, with a ping in between.
            let (b1, b2) = fb.split_at(fb.len() / 2);
            bytes.extend(server_frame(0x42, b1));
            bytes.extend(server_frame(0x89, b"!"));
            bytes.extend(server_frame(0x80, b2));
            let (mut cl, mut server) = client_over(bytes, Some(Inflate { d: Decompress::new(false), reset_each }));
            assert_eq!(cl.parse().unwrap().unwrap().as_str().unwrap().as_bytes(), a);
            assert_eq!(cl.parse().unwrap().unwrap().as_str().unwrap().as_bytes(), b);
            assert!(cl.parse().unwrap().is_none());
            // The ping was answered with a masked pong carrying the same payload.
            let mut pong = [0u8; 7];
            server.read_exact(&mut pong).unwrap();
            assert_eq!((pong[0], pong[1]), (0x8A, 0x81));
            assert_eq!(pong[6] ^ pong[2], b'!');
        }
    }

    #[test]
    fn plain_text_and_close_frames() {
        let mut bytes = server_frame(0x81, b"hello");
        let mut close = 1008u16.to_be_bytes().to_vec();
        close.extend_from_slice(b"Api Key Is Not Valid");
        bytes.extend(server_frame(0x88, &close));
        let (mut cl, _server) = client_over(bytes, None);
        assert_eq!(cl.parse().unwrap(), Some(Message::Text("hello".into())));
        let e = cl.parse().unwrap_err().to_string();
        assert!(e.contains("1008") && e.contains("Api Key Is Not Valid"), "{e}");
    }

    #[test]
    fn big_messages_inflate_fully() {
        let mut c = Compress::new(Compression::default(), false);
        let text: String = (0..20000).map(|i| format!("{i},")).collect();
        let f = deflate_msg(&mut c, text.as_bytes());
        let (mut cl, _server) = client_over(server_frame(0xC1, &f), Some(Inflate { d: Decompress::new(false), reset_each: false }));
        assert_eq!(cl.parse().unwrap().unwrap(), Message::Text(text));
    }
}
