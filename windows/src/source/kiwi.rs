//! Public web receivers: KiwiSDR, and the Web-888 that speaks the same language.
//!
//! The receiver sends IQ of one narrow channel (12, 20.25, 24 or 36 kHz) over a WebSocket:
//!
//! ```text
//! app ──▶ GET /<number>/SND (upgrade)                         receiver
//! app ──▶ "SET auth …"                     ◀── "MSG … audio_rate=… sample_rate=…"
//! app ──▶ "SET mod=iq … freq=…", "SET …"   ◀── "SND" flags, counter, S-meter, GPS time, samples
//! app ──▶ "SET keepalive" once a second
//! ```
//!
//! Such a receiver is somebody's own, lent to a handful of listeners at a time. So the app says who
//! it is, uses one connection, closes it at once on Stop, and never insists when it is refused.

use super::{IqBlock, Source, deliver, hw_freq};
use crate::dsp::C32;
use crate::settings::{FileFormat, SourceConfig};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Highest frequency of any of them (a Web-888), kHz.
const MAX_KHZ: f64 = 62_000.0;
/// The name under which the app contacts public services.
pub const USER_AGENT: &str = concat!("Etherlark/", env!("CARGO_PKG_VERSION"));

const DEFAULT_PORT: u16 = 8073;
/// Bytes before the samples: "SND", flags, counter (4), S-meter (2), GPS time (10).
const SND_HEADER: usize = 20;
const FLAG_STEREO: u8 = 0x08;
const FLAG_COMPRESSED: u8 = 0x10;
const FLAG_LITTLE_ENDIAN: u8 = 0x80;
/// Real messages hold a few kilobytes. The other end may be anything, so there are limits.
const MAX_MESSAGE: usize = 256 * 1024;
const MAX_HEAD: usize = 16 * 1024;
/// Gaps up to this many seconds are filled with silence, so that the time stays right.
const MAX_FILL_S: f64 = 10.0;

/// "host", "host:port" or "http://host:port/…" → host and port.
pub fn parse_address(s: &str) -> Result<(String, u16), String> {
    let s = s.trim();
    if s.to_ascii_lowercase().starts_with("https://") {
        return Err("this receiver only takes encrypted (https) connections, which the app can't make".into());
    }
    // a link without a port means that of the web
    let (s, port) = if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) { (&s[7..], 80) } else { (s, DEFAULT_PORT) };
    let s = s.split(['/', '?', '#']).next().unwrap_or("");
    let (host, port) = match s.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().map_err(|_| format!("\"{p}\" is not a port number"))?),
        None => (s, port),
    };
    // it goes into an HTTP request: letters, digits, dots and hyphens only
    if host.is_empty() || port == 0 || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err(format!("\"{host}\" is not a receiver address"));
    }
    Ok((host.to_string(), port))
}

/// Text from the receiver as shown to the user: printable and short.
fn shown(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(80).collect()
}

/// Sending side of the WebSocket, shared by the UI's commands and the reader's keepalive.
struct Commands {
    stream: TcpStream,
    mask: u32,
}

impl Commands {
    /// One masked frame; `op` 2 = binary (what the receiver expects), 8 = close, 10 = pong.
    fn frame(&mut self, op: u8, data: &[u8]) -> std::io::Result<()> {
        // the mask only has to vary, it protects nothing here
        self.mask = self.mask.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let m = self.mask.to_be_bytes();
        let mut f = vec![0x80 | op];
        if data.len() < 126 {
            f.push(0x80 | data.len() as u8);
        } else {
            f.push(0x80 | 126);
            f.extend((data.len() as u16).to_be_bytes());
        }
        f.extend(m);
        f.extend(data.iter().enumerate().map(|(i, b)| b ^ m[i & 3]));
        self.stream.write_all(&f)
    }
    fn send(&mut self, text: &str) -> Result<(), String> {
        self.frame(2, text.as_bytes()).map_err(|e| format!("receiver: {e}"))
    }
}

/// Receiving side: whole messages.
struct Messages {
    stream: TcpStream,
    buf: Vec<u8>,
}

impl Messages {
    fn take(&mut self, n: usize) -> Result<Vec<u8>, String> {
        let mut chunk = [0u8; 16 * 1024];
        while self.buf.len() < n {
            match self.stream.read(&mut chunk) {
                Ok(0) => return Err("the receiver closed the connection".into()),
                Ok(k) => self.buf.extend_from_slice(&chunk[..k]),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Err("the receiver stopped sending".into()),
            }
        }
        let rest = self.buf.split_off(n);
        Ok(std::mem::replace(&mut self.buf, rest))
    }

    fn next(&mut self, commands: &Mutex<Commands>) -> Result<Vec<u8>, String> {
        let mut msg = Vec::new();
        loop {
            let h = self.take(2)?;
            let len = match h[1] & 127 {
                126 => u16::from_be_bytes(self.take(2)?.try_into().unwrap()) as usize,
                127 => u64::from_be_bytes(self.take(8)?.try_into().unwrap()).min(usize::MAX as u64) as usize,
                n => n as usize,
            };
            if len > MAX_MESSAGE || msg.len() + len > MAX_MESSAGE {
                return Err("this doesn't look like a web receiver (message too long)".into());
            }
            let mask = if h[1] & 128 != 0 { Some(self.take(4)?) } else { None };
            let mut data = self.take(len)?;
            if let Some(m) = mask {
                data.iter_mut().enumerate().for_each(|(i, b)| *b ^= m[i & 3]);
            }
            match h[0] & 15 {
                8 => {
                    let why = shown(&String::from_utf8_lossy(data.get(2..).unwrap_or(&[])));
                    return Err(format!("the receiver ended the connection{}{why}", if why.is_empty() { "" } else { ": " }));
                }
                9 => drop(commands.lock().frame(10, &data)),
                10 => {}
                _ => {
                    msg.append(&mut data);
                    if h[0] & 128 != 0 {
                        return Ok(msg);
                    }
                }
            }
        }
    }
}

fn connect(host: &str, port: u16) -> Result<TcpStream, String> {
    let mut last = format!("receiver: {host} not found");
    // several addresses can belong to one name (IPv6 and IPv4)
    for a in (host, port).to_socket_addrs().map_err(|_| last.clone())?.take(4) {
        match TcpStream::connect_timeout(&a, Duration::from_secs(5)) {
            Ok(s) => return Ok(s),
            Err(e) => last = format!("receiver: could not connect to {host}:{port}: {e}"),
        }
    }
    Err(last)
}

/// Opens the WebSocket. Answers a redirect (receivers behind kiwisdr.com's proxy send one) once.
fn upgrade(host: &str, port: u16, may_redirect: bool) -> Result<(TcpStream, Vec<u8>), String> {
    let mut stream = connect(host, port)?;
    stream.set_nodelay(true).ok();
    stream.set_read_timeout(Some(Duration::from_secs(8))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();
    let number = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_secs());
    let request = format!(
        "GET /{number}/SND HTTP/1.1\r\nHost: {host}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: RXRoZXJsYXJrIGtleSAhIQ==\r\nSec-WebSocket-Version: 13\r\nUser-Agent: {USER_AGENT}\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).map_err(|e| format!("receiver: {e}"))?;
    let (mut buf, mut chunk) = (Vec::new(), [0u8; 4096]);
    let end = loop {
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        match stream.read(&mut chunk) {
            Ok(n) if n > 0 && buf.len() < MAX_HEAD => buf.extend_from_slice(&chunk[..n]),
            _ => return Err(format!("receiver: {host}:{port} doesn't answer like a web receiver")),
        }
    };
    let rest = buf.split_off(end + 4);
    let head = String::from_utf8_lossy(&buf).into_owned();
    let status = head.split_whitespace().nth(1).unwrap_or("").to_string();
    if status == "101" {
        return Ok((stream, rest));
    }
    let target = head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("location")).map(|(_, v)| v.trim()));
    if let (true, true, Some(t)) = (may_redirect, status.starts_with('3'), target) {
        let t = if t.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("ws://")) { format!("http://{}", &t[5..]) } else { t.to_string() };
        // without a port in the new address it is that of plain http
        let has_port = t.trim_start_matches("http://").split('/').next().is_some_and(|h| h.contains(':'));
        let (h, p) = parse_address(&t)?;
        return upgrade(&h, if has_port { p } else { 80 }, false);
    }
    Err(format!("receiver: {host}:{port} answered \"{}\" instead of opening a channel", shown(head.lines().next().unwrap_or(""))))
}

/// `key=value` pairs of a "MSG" message; the values are for looking at, so cut short.
fn pairs(msg: &[u8]) -> Vec<(String, String)> {
    String::from_utf8_lossy(msg.get(4..).unwrap_or(&[]))
        .split(' ')
        .filter(|p| !p.is_empty())
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .map(|(k, v)| (k.chars().take(40).collect(), v.chars().take(200).collect()))
        .collect()
}

/// The refusal in a message, if it is one.
fn refusal(k: &str, v: &str) -> Option<&'static str> {
    match k {
        "too_busy" => Some("all its places are taken. Try another receiver"),
        "down" => Some("it is switched off for listeners. Try another receiver"),
        "badp" if v == "1" => Some("it needs a password. Try another receiver"),
        "badp" if v != "0" && !v.is_empty() => Some("it doesn't admit this connection. Try another receiver"),
        "ip_limit" | "inactivity_timeout" | "kicked" => Some("its owner's time limit is reached. Try another receiver"),
        _ => None,
    }
}

pub struct KiwiSource {
    commands: Arc<Mutex<Commands>>,
    /// taken by the reader thread
    messages: Option<Messages>,
    cfg: SourceConfig,
    address: String,
    rate: u32,
    /// kHz the receiver adds to its frequencies (a converter at the owner's end)
    offset_khz: f64,
    running: Arc<AtomicBool>,
    freq: Arc<AtomicU64>,
    /// why it ended the connection, if it said so
    refused: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl KiwiSource {
    pub fn open(cfg: &SourceConfig) -> Result<Self, String> {
        let (host, port) = parse_address(&cfg.kiwi_address).map_err(|e| format!("receiver: {e}"))?;
        let (stream, buf) = upgrade(&host, port, true)?;
        let commands = Arc::new(Mutex::new(Commands {
            stream: stream.try_clone().map_err(|e| e.to_string())?,
            mask: Instant::now().elapsed().subsec_nanos() ^ std::process::id(),
        }));
        let mut messages = Messages { stream, buf };
        commands.lock().send("SET auth t=kiwi p=")?;
        // the receiver introduces itself; its sample rate comes last
        let begin = Instant::now();
        let mut info: HashMap<String, String> = HashMap::new();
        let mut closing = |e: String| {
            let _ = commands.lock().frame(8, &1000u16.to_be_bytes());
            format!("receiver {host}:{port}: {e}")
        };
        let rate = loop {
            if begin.elapsed() > Duration::from_secs(10) {
                return Err(closing("it connected but sent no samples. Its owner may only allow its web page, not apps".into()));
            }
            let m = messages.next(&commands).map_err(&mut closing)?;
            if !m.starts_with(b"MSG") {
                continue;
            }
            for (k, v) in pairs(&m) {
                if let Some(why) = refusal(&k, &v) {
                    return Err(closing(why.into()));
                }
                info.insert(k, v);
            }
            if let Some(r) = info.get("sample_rate").and_then(|r| r.parse::<f64>().ok()) {
                if !(1_000.0..=100_000.0).contains(&r) {
                    return Err(closing("it reports an impossible sample rate".into()));
                }
                break r.round() as u32;
            }
        };
        let audio_rate = info.get("audio_rate").and_then(|r| r.parse::<u32>().ok()).unwrap_or(rate);
        let number = |k: &str| info.get(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
        let s = Self {
            address: format!("{host}:{port}"),
            messages: Some(messages),
            cfg: cfg.clone(),
            rate,
            offset_khz: number("freq_offset").unwrap_or(0.0),
            running: Arc::new(AtomicBool::new(false)),
            freq: Arc::new(AtomicU64::new(hw_freq(cfg))),
            refused: Arc::default(),
            thread: None,
            commands,
        };
        let khz = hw_freq(cfg) as f64 / 1000.0 - s.offset_khz;
        if khz > MAX_KHZ {
            let _ = s.commands.lock().frame(8, &1000u16.to_be_bytes());
            return Err(format!("receiver {}: it only reaches shortwave, up to 30 or 60 MHz. Tune lower first", s.address));
        }
        {
            let mut c = s.commands.lock();
            c.send(&format!("SET AR OK in={audio_rate} out=44100"))?;
            for t in ["SET squelch=0 max=0", "SET genattn=0", "SET gen=0 mix=-1"] {
                c.send(t)?;
            }
            c.send(&format!("SET ident_user={USER_AGENT}"))?;
            c.send(&s.tuning(cfg))?;
            c.send(&gain(cfg))?;
            c.send("SET compression=0")?;
            c.send("SET keepalive")?;
        }
        Ok(s)
    }

    /// The whole band the receiver sends, less the edges of its filter.
    fn tuning(&self, cfg: &SourceConfig) -> String {
        let half = (self.rate as f64 * 0.49) as i32;
        // a receiver that reads low is tuned lower
        let khz = hw_freq(cfg) as f64 * (1.0 + cfg.ppm as f64 * 1e-6) / 1000.0 - self.offset_khz;
        format!("SET mod=iq low_cut=-{half} high_cut={half} freq={:.3}", khz.max(0.0))
    }
}

fn gain(cfg: &SourceConfig) -> String {
    format!("SET agc={} hang=0 thresh=-100 slope=6 decay=1000 manGain={}", cfg.kiwi_agc as u8, cfg.kiwi_gain.min(120))
}

/// The samples of a "SND" message: its counter and little-endian 16-bit I, Q.
fn samples(m: &[u8]) -> Option<(u32, Vec<u8>)> {
    if m.len() < SND_HEADER + 4 || !m.starts_with(b"SND") || m[3] & FLAG_STEREO == 0 || m[3] & FLAG_COMPRESSED != 0 {
        return None;
    }
    let counter = u32::from_le_bytes(m[4..8].try_into().unwrap());
    let d = &m[SND_HEADER..];
    let mut raw = d[..d.len() / 4 * 4].to_vec();
    if m[3] & FLAG_LITTLE_ENDIAN == 0 {
        raw.chunks_exact_mut(2).for_each(|p| p.swap(0, 1));
    }
    Some((counter, raw))
}

impl Source for KiwiSource {
    fn start(&mut self, tx: Sender<IqBlock>) -> Result<(), String> {
        let mut messages = self.messages.take().ok_or("receiver: already started")?;
        let (commands, running, freq, rate) = (self.commands.clone(), self.running.clone(), self.freq.clone(), self.rate);
        let address = self.address.clone();
        let refused = self.refused.clone();
        running.store(true, Ordering::SeqCst);
        self.thread = Some(
            std::thread::Builder::new()
                .name("kiwi-rx".into())
                .spawn(move || {
                    let mut alive = Instant::now();
                    let mut last: Option<u32> = None;
                    let mut why = String::new();
                    'rx: while running.load(Ordering::Relaxed) {
                        let m = match messages.next(&commands) {
                            Ok(m) => m,
                            Err(e) => {
                                why = e;
                                break;
                            }
                        };
                        if alive.elapsed() >= Duration::from_secs(1) {
                            alive = Instant::now();
                            if commands.lock().send("SET keepalive").is_err() {
                                break;
                            }
                        }
                        if m.starts_with(b"MSG") {
                            for (k, v) in pairs(&m) {
                                if let Some(r) = refusal(&k, &v) {
                                    why = r.into();
                                    *refused.lock() = Some(format!("receiver {address}: {why}"));
                                    break 'rx;
                                }
                            }
                            continue;
                        }
                        let Some((counter, mut raw)) = samples(&m) else { continue };
                        // lost messages: silence of the same length in front
                        let lost = last.map_or(0, |l| counter.wrapping_sub(l).wrapping_sub(1)) as usize;
                        last = Some(counter);
                        let jumped = lost as f64 * (raw.len() / 4) as f64 > MAX_FILL_S * rate as f64;
                        if lost > 0 && !jumped {
                            let n = raw.len();
                            raw.splice(0..0, std::iter::repeat_n(0u8, n * lost));
                        }
                        let mut samples: Vec<C32> = Vec::new();
                        super::convert_i16(&raw, &mut samples);
                        let blk = IqBlock { samples, raw, frequency: freq.load(Ordering::Relaxed), rate, jumped, lost: false };
                        if !deliver(&tx, blk, &running) {
                            break;
                        }
                    }
                    if running.swap(false, Ordering::SeqCst) && !why.is_empty() {
                        crate::log_line(&format!("receiver {address}: {why}"));
                    }
                    // don't keep a place on the receiver
                    let mut c = commands.lock();
                    let _ = c.frame(8, &1000u16.to_be_bytes());
                    let _ = c.stream.shutdown(std::net::Shutdown::Both);
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        {
            let mut c = self.commands.lock();
            let _ = c.frame(8, &1000u16.to_be_bytes());
            let _ = c.stream.shutdown(std::net::Shutdown::Both);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn apply(&mut self, cfg: &SourceConfig) -> Result<(), String> {
        let tuning = self.tuning(cfg);
        let mut c = self.commands.lock();
        if tuning != self.tuning(&self.cfg) {
            c.send(&tuning)?;
            self.freq.store(hw_freq(cfg), Ordering::Relaxed);
        }
        if gain(cfg) != gain(&self.cfg) {
            c.send(&gain(cfg))?;
        }
        drop(c);
        self.cfg = cfg.clone();
        Ok(())
    }

    fn refused(&self) -> Option<String> {
        self.refused.lock().clone()
    }

    fn rate(&self) -> Option<u32> {
        Some(self.rate)
    }

    fn raw_format(&self) -> FileFormat {
        FileFormat::Cs16
    }

    fn description(&self) -> String {
        format!("Web receiver {} ({} kHz)", self.address, self.rate as f64 / 1000.0)
    }
}

impl Drop for KiwiSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;

    fn text(stream: &mut TcpStream, data: &[u8]) -> std::io::Result<()> {
        let mut f = vec![0x82];
        if data.len() < 126 {
            f.push(data.len() as u8);
        } else {
            f.push(126);
            f.extend((data.len() as u16).to_be_bytes());
        }
        f.extend(data);
        stream.write_all(&f)
    }

    /// Reads the app's commands until it closes. Tells `first` when there is one.
    fn commands(mut stream: TcpStream, first: Sender<()>) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            let mut h = [0u8; 6];
            if stream.read_exact(&mut h).is_err() || h[0] & 15 == 8 {
                return out;
            }
            let mut d = vec![0u8; (h[1] & 127) as usize];
            stream.read_exact(&mut d).unwrap();
            d.iter_mut().enumerate().for_each(|(i, b)| *b ^= h[2 + (i & 3)]);
            out.push(String::from_utf8(d).unwrap());
            let _ = first.send(());
        }
    }

    /// A receiver that sends `intro`, then messages 0, 1, 2, 5, 6 … of 4 samples (I = counter).
    fn fake(intro: &'static str) -> (String, JoinHandle<(String, Vec<String>)>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = l.local_addr().unwrap().to_string();
        let t = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut b = [0u8];
                s.read_exact(&mut b).unwrap();
                head.push(b[0]);
            }
            s.write_all(b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n").unwrap();
            let reader = s.try_clone().unwrap();
            let (tx, first) = crossbeam_channel::unbounded();
            let r = std::thread::spawn(move || commands(reader, tx));
            // like a real one, it answers the login. Answering before reading it could lose it: on Windows
            // a connection closed with unread data takes what is on its way the other way with it
            first.recv_timeout(Duration::from_secs(3)).unwrap();
            text(&mut s, intro.as_bytes()).unwrap();
            for k in (0u32..3).chain(5..200) {
                let mut m = b"SND\x08".to_vec();
                m.extend(k.to_le_bytes());
                m.extend([0; 12]);
                for _ in 0..4 {
                    m.extend((k as i16 * 100).to_be_bytes());
                    m.extend((-7i16).to_be_bytes());
                }
                if text(&mut s, &m).is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            (String::from_utf8(head).unwrap(), r.join().unwrap())
        });
        (address, t)
    }

    fn config(address: &str) -> SourceConfig {
        SourceConfig { kiwi_address: address.into(), frequency: 4_998_000, ..Default::default() }
    }

    #[test]
    fn receives_retunes_and_says_who_it_is() {
        let (address, server) = fake("MSG badp=0 freq_offset=1000.000 audio_rate=12000 sample_rate=11999.9995");
        let cfg = config(&address);
        let mut s = KiwiSource::open(&cfg).unwrap();
        let (tx, rx) = crossbeam_channel::bounded(64);
        s.start(tx).unwrap();
        let mut got = Vec::new();
        while got.len() < 28 {
            let b = rx.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!((b.rate, b.frequency, b.raw.len()), (12_000, 4_998_000, b.samples.len() * 4));
            got.extend(b.samples);
        }
        // 3 and 4 were lost: silence instead, and the time stays right
        for (i, k) in [0, 1, 2, 0, 0, 5, 6].into_iter().enumerate() {
            assert_eq!((got[i * 4].re * 32768.0).round() as i32, k * 100, "message {i}");
        }
        assert_eq!((got[0].im * 32768.0).round(), -7.0);
        let mut other = cfg.clone();
        other.frequency = 77_500 + 1_000_000;
        s.apply(&other).unwrap();
        while rx.recv_timeout(Duration::from_secs(3)).unwrap().frequency != 1_077_500 {}
        s.stop();
        let (head, sent) = server.join().unwrap();
        assert!(head.contains(&format!("User-Agent: {USER_AGENT}\r\n")));
        assert!(sent.contains(&format!("SET ident_user={USER_AGENT}")), "{sent:?}");
        assert!(sent.contains(&"SET mod=iq low_cut=-5880 high_cut=5880 freq=3998.000".to_string()), "{sent:?}");
        assert!(sent.contains(&"SET mod=iq low_cut=-5880 high_cut=5880 freq=77.500".to_string()), "{sent:?}");
    }

    #[test]
    fn a_full_receiver_is_left_alone() {
        let (address, server) = fake("MSG too_busy=8");
        let e = KiwiSource::open(&config(&address)).err().unwrap();
        assert!(e.contains("places are taken"), "{e}");
        assert_eq!(server.join().unwrap().1, ["SET auth t=kiwi p="]);
    }

    #[test]
    fn addresses() {
        let ok = |s, h: &str, p| assert_eq!(parse_address(s), Ok((h.to_string(), p)));
        ok("sdr.example.org", "sdr.example.org", 8073);
        ok(" http://sdr.example.org:8074/?f=77.5 ", "sdr.example.org", 8074);
        ok("http://1234.proxy.example.org", "1234.proxy.example.org", 80);
        for bad in ["", "https://sdr.example.org", "a b:8073", "x\r\nHost: y", "sdr:0", "sdr:99999"] {
            assert!(parse_address(bad).is_err(), "{bad:?}");
        }
    }
}
