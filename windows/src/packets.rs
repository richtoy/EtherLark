//! The packets in a Wi-Fi recording: a list of all of them, and each one again for a closer look.
//! A frozen piece of the running signal is a recording too, only not in a file.
//!
//! ```text
//!  file ─▶ "packet-list" thread: the WIFI mode's receiver, as fast as it can ─▶ Index (the list)
//!    └──▶ Recording::samples: only the piece around one packet ─▶ ui::microscope
//! ```
//!
//! A recording at 20 MS/s grows by 40 MB a second, so it is never held in memory as a whole.
//! [`Entry`] remembers where in the file a packet is and what the receiver took off its samples,
//! so that opening it gives the decoder the same input again.

use crate::dsp::C32;
use crate::dsp::wifi::{Burst, BurstKind, DsssResult, WifiReceiver, parse_mac, parse_mac_header};
use crate::freeze::Frozen;
use crate::settings::{FileFormat, SourceConfig};
use crate::source::{convert, file::parse_file_name};
use parking_lot::Mutex;
use rfa_wireless::ofdm::{OfdmKind, OfdmResult};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The only sample rate the Wi-Fi decoder works at.
pub const RATE: u32 = 20_000_000;
/// Samples per block, as in playback (50 ms): the list is then the same as in the WIFI mode.
const BLOCK: usize = RATE as usize / 20;
/// Fed to the receiver after the end of the file: it only judges a packet some time later.
const FLUSH: usize = 20_000;
/// What is saved before and after a packet, 100 µs: the receiver needs to hear the noise.
const MARGIN: u64 = 2000;

#[derive(Clone, Debug)]
enum Place {
    File(PathBuf),
    Memory(Frozen),
}

/// An IQ file, read piece by piece, or a frozen signal.
#[derive(Clone, Debug)]
pub struct Recording {
    place: Place,
    pub format: FileFormat,
    /// 0 if unknown
    pub center: u64,
    /// in samples
    pub len: u64,
}

impl Recording {
    /// Format, rate and frequency come from the file's name, or else from `cfg` if that is about
    /// the same file (the Source panel lets one enter them).
    pub fn open(path: &Path, cfg: &SourceConfig) -> Result<Self, String> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let (freq, rate, format) = parse_file_name(&name);
        let same = Path::new(&cfg.file_path) == path;
        let rate = rate.or(same.then_some(cfg.file_rate)).unwrap_or(RATE);
        let format = format.or(same.then_some(cfg.file_format)).unwrap_or(FileFormat::Cs8);
        if rate != RATE {
            return Err(format!(
                "{name} has {:.3} million samples a second. The Microscope reads Wi-Fi recordings, \
                 and those need 20 million (a HackRF).",
                rate as f64 / 1e6
            ));
        }
        let bytes = std::fs::metadata(path).map_err(|e| format!("Could not open {name}: {e}"))?.len();
        let len = bytes / format.bytes_per_sample() as u64;
        if len == 0 {
            return Err(format!("{name} is empty."));
        }
        Ok(Self {
            place: Place::File(path.into()),
            format,
            center: freq.or(same.then_some(cfg.file_frequency)).unwrap_or(0),
            len,
        })
    }

    /// The last moments of the running signal. None if they are not at the rate that Wi-Fi needs.
    pub fn frozen(f: Frozen) -> Option<Self> {
        (f.tuning.rate == RATE && f.len() > 0).then(|| Self {
            format: f.tuning.format,
            center: f.tuning.center as u64,
            len: f.len(),
            place: Place::Memory(f),
        })
    }

    pub fn is_frozen(&self) -> bool {
        matches!(self.place, Place::Memory(_))
    }

    /// The file's name, or what was frozen.
    pub fn name(&self) -> String {
        match &self.place {
            Place::File(p) => p.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            Place::Memory(f) => format!("Frozen: {:.2} s at {:.1} MHz", f.seconds(), f.tuning.center / 1e6),
        }
    }

    /// The file's bytes for samples `from..to`, as far as they exist.
    fn raw(&self, from: u64, to: u64) -> std::io::Result<Vec<u8>> {
        let bps = self.format.bytes_per_sample() as u64;
        let (from, to) = (from.min(self.len), to.min(self.len));
        let path = match &self.place {
            Place::File(p) => p,
            Place::Memory(f) => return Ok(f.raw(from, to)),
        };
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(from * bps))?;
        let mut raw = vec![0; (to.saturating_sub(from) * bps) as usize];
        f.read_exact(&mut raw)?;
        Ok(raw)
    }

    pub fn samples(&self, from: u64, to: u64) -> Result<Vec<C32>, String> {
        let raw = self.raw(from, to).map_err(|e| format!("Could not read the recording: {e}"))?;
        let mut x = Vec::new();
        convert(self.format, &raw, &mut x);
        Ok(x)
    }

    /// A name for the packet at `start` when saved, from which the app knows how to read the file.
    /// (It doesn't tell whose packet it is.)
    pub fn packet_name(&self, start: u64) -> String {
        format!(
            "packet_{}us_{}Hz_{RATE}sps.{}",
            start / (RATE as u64 / 1_000_000),
            self.center,
            self.format.ext()
        )
    }

    /// Writes the packet to a recording of its own, bit for bit, with a little of what is around it.
    pub fn save(&self, start: u64, len: u64, to: &Path) -> Result<(), String> {
        // creating the file would empty the recording itself
        if let Place::File(path) = &self.place {
            if let (Ok(a), Ok(b)) = (to.canonicalize(), path.canonicalize()) {
                if a == b {
                    return Err("That is the recording itself. Choose another name.".into());
                }
            }
        }
        self.raw(start.saturating_sub(MARGIN), start + len + MARGIN)
            .and_then(|raw| File::create(to)?.write_all(&raw))
            .map_err(|e| format!("Could not save the packet: {e}"))
    }
}

/// How far the Microscope can take a packet apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// 802.11a/g, and 802.11b at 1 and 2 Mbit/s: all steps
    Full,
    /// 802.11n, ac and ax, and the fast ones of 802.11b: up to the first header
    Header,
    /// not at all
    No,
}

/// One line of the list.
#[derive(Clone, Debug)]
pub struct Entry {
    /// first sample in the file, and length in samples
    pub start: u64,
    pub len: u64,
    pub name: &'static str,
    pub depth: Depth,
    /// 802.11b, which is sent in quite another way than all the rest
    pub old: bool,
    pub rate_kbps: u32,
    /// 0 = not known
    pub bytes: usize,
    pub power_db: f32,
    /// the noise at the time
    pub noise_db: f32,
    pub from: Option<[u8; 6]>,
    pub to: Option<[u8; 6]>,
    pub ssid: Option<String>,
    /// Some = its checksum was read, and fits or not
    pub fcs_ok: Option<bool>,
    /// the radio's constant offset, which the receiver took off
    pub dc: C32,
}

impl Entry {
    /// The same names as in the WIFI mode's list.
    fn new(b: &Burst, noise_db: f32, dc: C32) -> Self {
        let mut e = Self {
            start: b.start,
            len: b.len as u64,
            name: match b.kind {
                BurstKind::Ofdm => "OFDM (header unreadable)",
                BurstKind::Dsss => "802.11b (not readable)",
                BurstKind::Other => "Other",
            },
            depth: Depth::No,
            old: false,
            rate_kbps: 0,
            bytes: 0,
            power_db: b.power_db,
            noise_db,
            from: None,
            to: None,
            ssid: None,
            fcs_ok: None,
            dc,
        };
        let mut mac = None;
        if let DsssResult::Frame(f) = &b.dsss {
            (e.old, e.depth) = (true, Depth::Full);
            e.rate_kbps = f.rate_kbps;
            e.bytes = f.psdu.len();
            if f.rate_kbps > 2000 {
                e.name = "802.11b CCK (not decoded)";
                e.depth = Depth::Header;
            } else {
                e.name = "802.11b (checksum wrong)";
                e.fcs_ok = Some(f.fcs_ok);
                mac = f.fcs_ok.then(|| parse_mac(&f.psdu)).flatten();
            }
        }
        if let Some(OfdmResult::Frame(f)) = &b.ofdm {
            e.bytes = f.length as usize;
            e.depth = Depth::Header;
            e.name = kind_name(f.kind);
            if f.kind == OfdmKind::Legacy {
                e.rate_kbps = f.rate_mbps as u32 * 1000;
                if f.payload_read {
                    e.depth = Depth::Full;
                }
                if f.partial {
                    mac = parse_mac_header(&f.psdu);
                } else if f.payload_read {
                    e.name = "802.11a/g (checksum wrong)";
                    e.fcs_ok = Some(f.fcs_ok);
                    mac = f.fcs_ok.then(|| parse_mac(&f.psdu)).flatten();
                }
            }
        }
        if let Some(m) = mac {
            e.name = m.name;
            (e.from, e.to, e.ssid) = (m.addr2, m.addr1, m.ssid);
        }
        e
    }

    pub fn seconds(&self) -> f64 {
        self.start as f64 / RATE as f64
    }
}

pub fn kind_name(k: OfdmKind) -> &'static str {
    match k {
        OfdmKind::Legacy => "802.11a/g",
        OfdmKind::Ht => "802.11n",
        OfdmKind::Vht => "802.11ac",
        OfdmKind::He => "802.11ax",
    }
}

/// The list, growing while the thread goes through the file.
#[derive(Default)]
struct Shared {
    /// in order of time
    entries: Mutex<Vec<Entry>>,
    /// samples done
    done: AtomicU64,
    finished: AtomicBool,
    stop: AtomicBool,
    error: Mutex<Option<String>>,
}

/// Dropping it ends the thread.
pub struct Index(Arc<Shared>);

impl Drop for Index {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

impl Index {
    /// `threshold_db`: as set in the WIFI mode.
    pub fn build(rec: &Recording, threshold_db: f32) -> Self {
        let shared = Arc::new(Shared::default());
        let (s, rec) = (shared.clone(), rec.clone());
        let spawned = std::thread::Builder::new().name("packet-list".into()).spawn(move || {
            if let Err(e) = scan(&rec, threshold_db, &s) {
                *s.error.lock() = Some(format!("Could not read all of the recording: {e}"));
            }
            s.finished.store(true, Ordering::Release);
        });
        if let Err(e) = spawned {
            *shared.error.lock() = Some(e.to_string());
            shared.finished.store(true, Ordering::Release);
        }
        Self(shared)
    }
    pub fn entries(&self) -> parking_lot::MutexGuard<'_, Vec<Entry>> {
        self.0.entries.lock()
    }
    /// Samples of the file gone through.
    pub fn done(&self) -> u64 {
        self.0.done.load(Ordering::Relaxed)
    }
    pub fn finished(&self) -> bool {
        self.0.finished.load(Ordering::Acquire)
    }
    pub fn error(&self) -> Option<String> {
        self.0.error.lock().clone()
    }
}

fn scan(rec: &Recording, threshold_db: f32, s: &Shared) -> std::io::Result<()> {
    let mut rx = WifiReceiver::new(threshold_db);
    let (mut x, mut found) = (Vec::with_capacity(BLOCK), Vec::new());
    let add = |rx: &WifiReceiver, found: &mut Vec<Burst>| {
        let (noise, dc) = (rx.noise_db(), rx.dc());
        let mut list = s.entries.lock();
        for b in found.drain(..).filter(|b| b.start < rec.len) {
            // packets found by their preamble come a little late
            let at = list.partition_point(|e| e.start <= b.start);
            list.insert(at, Entry::new(&b, noise, dc));
        }
    };
    let mut left = rec.len;
    while left > 0 && !s.stop.load(Ordering::Relaxed) {
        let n = left.min(BLOCK as u64) as usize;
        let at = rec.len - left;
        let raw = rec.raw(at, at + n as u64)?;
        x.clear();
        convert(rec.format, &raw, &mut x);
        rx.process(&x, &mut found);
        add(&rx, &mut found);
        left -= n as u64;
        s.done.store(rec.len - left, Ordering::Relaxed);
    }
    // silence, for the receiver to finish the last packets
    x.clear();
    x.resize(FLUSH, rx.dc());
    rx.process(&x, &mut found);
    add(&rx, &mut found);
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use rfa_wireless::example::{beacon_psdu, channel, ofdm_packet};

    /// Writes `x` as a HackRF recording would be. The caller removes it.
    pub fn write_recording(name: &str, x: &[C32]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("etherlark-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("RFA_test_5180000000Hz_20000000sps.cs8");
        let raw: Vec<u8> = (x.iter())
            .flat_map(|v| [v.re, v.im])
            .map(|v| (v * 30.0).round().clamp(-128.0, 127.0) as i8 as u8)
            .collect();
        std::fs::write(&path, raw).unwrap();
        path
    }

    /// A beacon, a data packet that is too long to be read whole, an acknowledgement; four times.
    pub fn traffic() -> Vec<C32> {
        let crc = |mut f: Vec<u8>| {
            f.extend(rfa_wireless::wifi::crc32(&f).to_le_bytes());
            f
        };
        let mut data = vec![0x88, 0x01, 0x30, 0x00];
        data.extend([[0x02, 1, 1, 1, 1, 1], [0x02, 2, 2, 2, 2, 2], [0x02, 3, 3, 3, 3, 3]].concat());
        data.extend([0x50, 0x01, 0, 0]);
        let short = crc([&data[..], &b"a secret"[..]].concat());
        let long = crc([&data[..], &[0x55; 1200][..]].concat());
        let ack = crc([&[0xD4, 0, 0, 0][..], &[0x02, 2, 2, 2, 2, 2]].concat());
        let mut x = Vec::new();
        for i in 0..4 {
            let name = format!("Test {i}");
            let beacon = beacon_psdu(&name, [0x02, 0, 0, 0, 0, i], 36);
            for (k, (p, rate)) in [(&beacon, 6), (&short, 24), (&long, 54), (&ack, 24)].into_iter().enumerate() {
                let seed = i as u32 * 10 + k as u32 + 1;
                x.extend(channel(&ofdm_packet(p, rate), 37_000.0, 26.0, seed));
            }
        }
        x
    }

    pub fn whole_list(rec: &Recording) -> Vec<Entry> {
        let index = Index::build(rec, 8.0);
        while !index.finished() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(index.error(), None);
        assert_eq!(index.done(), rec.len);
        let list = index.entries().clone();
        list
    }

    #[test]
    fn lists_every_packet() {
        let path = write_recording("list", &traffic());
        let rec = Recording::open(&path, &SourceConfig::default()).unwrap();
        assert_eq!((rec.center, rec.format), (5_180_000_000, FileFormat::Cs8));
        let list = whole_list(&rec);
        let names: Vec<_> = list.iter().map(|e| e.name).collect();
        assert_eq!(names, ["Beacon", "QoS Data", "QoS Data", "ACK"].repeat(4));
        assert!(list.is_sorted_by_key(|e| e.start));
        assert!(list.iter().all(|e| e.depth == Depth::Full));
        assert_eq!(list[4].ssid.as_deref(), Some("Test 1"));
        // too long to be read whole, so its checksum isn't known
        assert_eq!((list[1].fcs_ok, list[2].fcs_ok), (Some(true), None));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// A packet saved by itself is found in its little file, and is the same.
    #[test]
    fn saved_packet_is_a_recording() {
        let path = write_recording("save", &traffic());
        let rec = Recording::open(&path, &SourceConfig::default()).unwrap();
        for e in whole_list(&rec) {
            let small = path.with_file_name(rec.packet_name(e.start));
            rec.save(e.start, e.len, &small).unwrap();
            let one = Recording::open(&small, &SourceConfig::default()).unwrap();
            assert_eq!((one.center, one.format), (rec.center, rec.format));
            assert!(one.len <= e.len + 2 * MARGIN);
            let list = whole_list(&one);
            assert_eq!(list.len(), 1, "{e:?}\n{list:?}");
            assert_eq!((list[0].name, list[0].bytes, &list[0].ssid), (e.name, e.bytes, &e.ssid));
        }
        let before = std::fs::read(&path).unwrap();
        assert!(rec.save(0, 100, &path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    /// cargo test --release packets_demo -- --ignored
    /// Writes a made-up recording of one second to look at in the app: `$DEMO`, or a file in the
    /// current folder.
    #[test]
    #[ignore]
    fn packets_demo() {
        let one = traffic();
        let quiet = channel(&[C32::new(0.0016, 0.0); 400], 0.0, -30.0, 3);
        let mut x = Vec::with_capacity(RATE as usize);
        while x.len() < RATE as usize {
            x.extend_from_slice(&one);
            (0..(x.len() / 7919) % 90 + 10).for_each(|_| x.extend_from_slice(&quiet));
        }
        let from = write_recording("demo", &x);
        let to = std::env::var("DEMO").unwrap_or("demo_5180000000Hz_20000000sps.cs8".into());
        std::fs::copy(&from, to).unwrap();
        std::fs::remove_dir_all(from.parent().unwrap()).unwrap();
    }

    #[test]
    fn other_rates_are_refused() {
        let cfg = SourceConfig::default();
        let e = Recording::open(Path::new("RFA_1_97000000Hz_2400000sps.cu8"), &cfg).unwrap_err();
        assert!(e.contains("2.400 million"), "{e}");
    }
}
