//! IQ file playback in real time (cu8, cs8, cs16, cf32), with pause, jump and loop.
//!
//! ```text
//!  UI ──▶ Playback (pause, jump, piece to loop) ──▶ "file-rx" thread ──IqBlock, 50 ms──▶ engine
//!     ◀── position ─────────────────────────────────┘
//! ```

use super::{IqBlock, Source, convert, deliver};
use crate::settings::{FileFormat, SourceConfig};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// The controls of a playing file, shared by the UI and the reader thread. Places are samples
/// from the start of the file.
pub struct Playback {
    /// samples in the file
    pub len: u64,
    pub rate: u32,
    state: Mutex<PlayState>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayState {
    pub paused: bool,
    /// start again at the end
    pub repeat: bool,
    /// first sample of the piece to repeat, and one past its last; None = the whole file
    pub piece: Option<(u64, u64)>,
    /// where the next block starts
    pub pos: u64,
    /// `pos` was set by [`Playback::jump`]
    jumped: bool,
}

impl PlayState {
    /// Where the block that starts at `pos` must stop, and where it then goes on. A piece only
    /// holds the playback once it is inside: before it, one hears what leads up to it.
    fn turn(&self, len: u64) -> (u64, Option<u64>) {
        match self.piece {
            Some((a, b)) if self.repeat && self.pos <= b => (b, Some(a)),
            _ => (len, self.repeat.then_some(0)),
        }
    }
}

impl Playback {
    /// The shortest piece that can be looped, in samples: 10 ms.
    fn shortest(&self) -> u64 {
        (self.rate as u64 / 100).max(1)
    }
    pub fn state(&self) -> PlayState {
        *self.state.lock()
    }
    pub fn pause(&self, on: bool) {
        self.state.lock().paused = on;
    }
    pub fn set_repeat(&self, on: bool) {
        self.state.lock().repeat = on;
    }
    /// Goes on at sample `to`, also when paused (it then waits there). Outside the piece being
    /// repeated, that is given up: otherwise the jump would be undone at once.
    pub fn jump(&self, to: u64) {
        let mut s = self.state.lock();
        s.pos = to.min(self.len.saturating_sub(1));
        s.jumped = true;
        if s.piece.is_some_and(|(a, b)| !(a..b).contains(&s.pos)) {
            s.piece = None;
        }
    }
    /// Repeats the piece from `a` to `b` (in any order), or the whole file with None.
    pub fn set_piece(&self, piece: Option<(u64, u64)>) {
        let mut s = self.state.lock();
        s.piece = piece.map(|(a, b)| {
            let (a, b) = (a.min(b), a.max(b).min(self.len));
            let b = b.max(a + self.shortest()).min(self.len);
            (a.min(b.saturating_sub(self.shortest())), b)
        });
        if let Some((a, b)) = s.piece {
            s.repeat = true;
            if !(a..b).contains(&s.pos) {
                (s.pos, s.jumped) = (a, true);
            }
        }
    }
}

pub struct FileSource {
    cfg: SourceConfig,
    playback: Arc<Playback>,
    /// Shared with the reader thread; set false to make it exit.
    running: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

/// Reads frequency and sample rate from names like `RFA_20261126_1200_97000000Hz_2400000sps.cu8`
/// or SDR# / gqrx style names (`..._97000000Hz_...`, `..._2400000sps...` / `..._2.4MSPS...`).
pub fn parse_file_name(name: &str) -> (Option<u64>, Option<u32>, Option<FileFormat>) {
    let lower = name.to_ascii_lowercase();
    let fmt = std::path::Path::new(&lower)
        .extension()
        .and_then(|e| e.to_str())
        .and_then(FileFormat::from_ext);
    let mut freq = None;
    let mut rate = None;
    // split the name into tokens and recognise "<number>[k|m]hz" and "<number>[k|m]sps"
    for part in lower.split(|c: char| c == '_' || c == '-' || c == ' ' || c == '.') {
        if let Some(v) = part.strip_suffix("hz") {
            if let Some(k) = v.strip_suffix('k') {
                freq = k.parse::<f64>().ok().map(|f| (f * 1e3) as u64);
            } else if let Some(m) = v.strip_suffix('m') {
                freq = m.parse::<f64>().ok().map(|f| (f * 1e6) as u64);
            } else if let Ok(f) = v.parse::<u64>() {
                freq = Some(f);
            }
        } else if let Some(v) = part.strip_suffix("msps") {
            rate = v.parse::<f64>().ok().map(|r| (r * 1e6) as u32);
        } else if let Some(v) = part.strip_suffix("ksps") {
            rate = v.parse::<f64>().ok().map(|r| (r * 1e3) as u32);
        } else if let Some(v) = part.strip_suffix("sps") {
            rate = v.parse::<u32>().ok();
        }
    }
    (freq, rate, fmt)
}

impl FileSource {
    pub fn open(cfg: &SourceConfig) -> Result<Self, String> {
        if cfg.file_path.is_empty() {
            return Err("Choose an IQ file first (Source panel).".into());
        }
        let bytes = File::open(&cfg.file_path)
            .and_then(|f| f.metadata())
            .map_err(|e| format!("Could not open {}: {e}", cfg.file_path))?
            .len();
        Ok(Self {
            cfg: cfg.clone(),
            playback: Arc::new(Playback {
                len: bytes / cfg.file_format.bytes_per_sample() as u64,
                rate: cfg.file_rate.max(1000),
                state: Mutex::new(PlayState {
                    paused: false,
                    repeat: cfg.file_repeat,
                    piece: None,
                    pos: 0,
                    jumped: false,
                }),
            }),
            running: Arc::new(AtomicBool::new(false)),
            thread: None,
        })
    }
}

impl Source for FileSource {
    fn start(&mut self, tx: Sender<IqBlock>) -> Result<(), String> {
        let f = File::open(&self.cfg.file_path).map_err(|e| e.to_string())?;
        let mut rd = BufReader::with_capacity(1 << 20, f);
        let fmt = self.cfg.file_format;
        let rate = self.cfg.file_rate.max(1000);
        let freq = self.cfg.file_frequency;
        let play = self.playback.clone();
        let running = self.running.clone();
        running.store(true, Ordering::SeqCst);
        self.thread = Some(
            std::thread::Builder::new()
                .name("file-rx".into())
                .spawn(move || {
                    // 50 ms blocks, like a real device would deliver
                    let block_samples = (rate as usize / 20).max(1024);
                    let bps = fmt.bytes_per_sample();
                    let mut start = Instant::now();
                    let mut sent: u64 = 0;
                    // where the file is being read, in samples
                    let mut at = 0;
                    while running.load(Ordering::Relaxed) {
                        let mut st = play.state.lock();
                        if st.paused {
                            drop(st);
                            std::thread::sleep(Duration::from_millis(15));
                            // afterwards at normal speed, without catching up
                            (start, sent) = (Instant::now(), 0);
                            continue;
                        }
                        let jumped = std::mem::take(&mut st.jumped);
                        let copy = *st;
                        drop(st);
                        let mut st = copy;
                        let mut raw = vec![0u8; block_samples * bps];
                        // read() may return less than asked; loop until the block is full, going
                        // back at the end of the file, or of the piece that is repeated
                        let mut got = 0;
                        while got < raw.len() {
                            let (stop, back) = st.turn(play.len);
                            if st.pos >= stop {
                                match back {
                                    Some(b) if b < stop => {
                                        st.pos = b;
                                        continue;
                                    }
                                    _ => break,
                                }
                            }
                            if at != st.pos {
                                if rd.seek(SeekFrom::Start(st.pos * bps as u64)).is_err() {
                                    break;
                                }
                                at = st.pos;
                            }
                            let want = (raw.len() - got).min((stop - st.pos) as usize * bps);
                            if rd.read_exact(&mut raw[got..got + want]).is_err() {
                                break;
                            }
                            got += want;
                            st.pos += (want / bps) as u64;
                            at = st.pos;
                        }
                        if got == 0 {
                            break;
                        }
                        raw.truncate(got);
                        {
                            // a jump made meanwhile counts
                            let mut now = play.state.lock();
                            if !now.jumped {
                                now.pos = st.pos;
                            }
                        }
                        let mut samples = Vec::new();
                        convert(fmt, &raw, &mut samples);
                        sent += samples.len() as u64;
                        let blk = IqBlock { samples, raw, frequency: freq, rate, jumped, lost: false };
                        if !deliver(&tx, blk, &running) {
                            break;
                        }
                        // pace to real time: sleep until wall-clock time catches up with the
                        // amount of signal sent (no drift, since it's measured from the start)
                        let due = Duration::from_secs_f64(sent as f64 / rate as f64);
                        let el = start.elapsed();
                        if due > el {
                            std::thread::sleep(due - el);
                        }
                    }
                    running.store(false, Ordering::SeqCst);
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    fn stop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn apply(&mut self, _cfg: &SourceConfig) -> Result<(), String> {
        Ok(())
    }

    fn raw_format(&self) -> FileFormat {
        self.cfg.file_format
    }

    fn description(&self) -> String {
        let name = std::path::Path::new(&self.cfg.file_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("File {name}")
    }

    fn fixed_tuning(&self) -> Option<(u64, u32)> {
        Some((self.cfg.file_frequency, self.cfg.file_rate))
    }

    fn playback(&self) -> Option<Arc<Playback>> {
        Some(self.playback.clone())
    }
}

impl Drop for FileSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A file whose samples tell their place, played by the real reader thread.
    fn counting(name: &str, len: u32, rate: u32) -> (FileSource, crossbeam_channel::Receiver<IqBlock>) {
        let path = std::env::temp_dir().join(format!("etherlark-{}-{name}.cf32", std::process::id()));
        let raw: Vec<u8> = (0..len).flat_map(|i| [i as f32, 0.0]).flat_map(f32::to_le_bytes).collect();
        std::fs::write(&path, raw).unwrap();
        let mut src = FileSource::open(&SourceConfig {
            file_path: path.to_string_lossy().into_owned(),
            file_format: FileFormat::Cf32,
            file_rate: rate,
            file_repeat: true,
            ..Default::default()
        })
        .unwrap();
        let (tx, rx) = crossbeam_channel::bounded(1);
        src.start(tx).unwrap();
        (src, rx)
    }
    fn places(b: &IqBlock) -> Vec<u64> {
        b.samples.iter().map(|v| v.re as u64).collect()
    }
    fn after_jump(rx: &crossbeam_channel::Receiver<IqBlock>) -> IqBlock {
        (0..10).map(|_| rx.recv().unwrap()).find(|b| b.jumped).expect("a block marked as jumped")
    }

    #[test]
    fn jump_gives_the_same_samples_again() {
        let (mut src, rx) = counting("jump", 200_000, 1_000_000);
        let play = src.playback().unwrap();
        assert_eq!(play.len, 200_000);
        assert_eq!(places(&rx.recv().unwrap()), (0..50_000).collect::<Vec<_>>());
        for _ in 0..2 {
            play.jump(123_456);
            assert_eq!(places(&after_jump(&rx)), (123_456..173_456).collect::<Vec<_>>());
        }
        // the end of the file runs on into its beginning
        let next = rx.recv().unwrap();
        assert!(!next.jumped);
        assert_eq!(places(&next), (173_456..200_000).chain(0..23_456).collect::<Vec<_>>());
        src.stop();
    }

    #[test]
    fn a_piece_is_repeated_until_one_jumps_out_of_it() {
        let (mut src, rx) = counting("piece", 200_000, 1_000_000);
        let play = src.playback().unwrap();
        play.set_piece(Some((120_000, 100_000))); // the ends in any order
        let first = places(&after_jump(&rx));
        let wrong = (0..50_000).find(|&i| first[i] != 100_000 + i as u64 % 20_000);
        assert_eq!(wrong.map(|i| (i, first[i])), None);
        play.jump(5_000);
        assert_eq!(play.state().piece, None);
        assert_eq!(places(&after_jump(&rx))[0], 5_000);
        // too short a piece is made longer, also at the very end
        play.set_piece(Some((199_999, 199_999)));
        assert_eq!(play.state().piece, Some((190_000, 200_000)));
        src.stop();
    }

    /// Nobody takes the blocks any more, as when the engine itself asks for the stop.
    #[test]
    fn stops_with_a_full_channel() {
        let (mut src, rx) = counting("full", 200_000, 1_000_000);
        while !rx.is_full() {
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(100)); // now it waits for room
        let (done, stopped) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            src.stop();
            let _ = done.send(());
        });
        stopped.recv_timeout(Duration::from_secs(3)).expect("stop() hangs");
    }

    #[test]
    fn pause_holds_the_place() {
        let (mut src, rx) = counting("pause", 200_000, 1_000_000);
        let play = src.playback().unwrap();
        play.pause(true);
        while rx.recv_timeout(Duration::from_millis(200)).is_ok() {}
        let at = play.state().pos;
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(play.state().pos, at);
        play.pause(false);
        assert_eq!(places(&rx.recv().unwrap())[0], at);
        src.stop();
    }

    #[test]
    fn parses_names() {
        let (f, r, fmt) = parse_file_name("RFA_20261126_2100_97000000Hz_2400000sps.cu8");
        assert_eq!(f, Some(97_000_000));
        assert_eq!(r, Some(2_400_000));
        assert_eq!(fmt, Some(FileFormat::Cu8));
        let (f, r, _) = parse_file_name("gqrx_20200101_225000_100000000_2000000_fc.raw");
        assert_eq!((f, r), (None, None));
        let (f, r, _) = parse_file_name("HDSDR_20200101_225000Z_7100kHz_RF.cs16");
        assert_eq!(f, Some(7_100_000));
        let _ = r;
    }
}
