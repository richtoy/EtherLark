//! ADS-B, AIS, pager, smart home, remote control, combined (ISM), weather and tyre sensor, Zigbee, weather balloon and slow signal reception without a window, for tests and comparisons. Receive only.
//!
//! ```text
//! etherlark --decode adsb|ais|pager|home|remote|sensor|ism|zigbee|balloon|slow [--rtl | --hackrf | --file F | --web HOST:PORT] [--seconds N] [--freq 169.65M]
//!           [--gain dB] [--amp] [--lna dB] [--vga dB] [--ppm N] [--list] [--show-text]
//!           [--record file]
//! ```
//!
//! Defaults: RTL-SDR, 30 s, 1090, 162, 169.65, 869.09 or 433.92 MHz, gain 49.6 dB (ADS-B), 38.6 dB (AIS) or 28 dB (others),
//! HackRF amp off, LNA 32 (home: 24), VGA 30. A file is read as fast as it can be decoded; frequency, rate and
//! format come from its name. `--record` also saves the raw IQ.
//!
//! `--list` prints one line per ADS-B message (hexadecimal) or AIS message ("!AIVDM" sentences), as other decoders do. Pager texts
//! and the codes of remotes are only counted unless `--show-text` is given: they can hold personal
//! data, or open a door. The numbers of tyre sensors are left out in the same way: each belongs to one car. For the same reason the addresses of smart home devices are replaced by letters unless `--show-addresses` is given;
//! `--list` then prints every packet (for sensors: when each was heard, and unknown signals), and `--headers` adds the first bytes of each frame, with
//! addresses as they were sent.
//!
//! `zigbee` needs `--hackrf` (at 20 MS/s) or a file, and takes `--channel` 11 to 26; without it, all
//! channels in turn. Its addresses are replaced by numbers, too. Of its frames, `--headers` shows nothing.
//!
//! `balloon` listens to the whole band (400 to 406 MHz) with a HackRF, and with an RTL-SDR to 2.2 MHz around
//! `--freq` (401.105 MHz). `--list` prints every position. Gains: 49.6 dB, or LNA 40, VGA 24.
//!
//! `slow` prints the strongest line within `--capture` (5) Hz of `--freq` + `--offset` every 10 s,
//! measured over `--time` (30) s, and the unrest of its phase in a `--width` (1) Hz filter over the
//! last 5 minutes, with the drift taken out if `--track` is given. `--web` receives from a Web-888
//! or KiwiSDR. `--eye` 2fsk, 4fsk, 2ask, 4ask, 2pm, 4pm, bpsk, qpsk, 8psk, dbpsk, dqpsk or d8psk adds
//! an eye pattern's figures of the last `--symbols` (100) at `--baud` (1), with `--shape` none,
//! gauss:0.5, rrc:0.35 or rc:0.35, and without the receive filter with `--no-filter`.
//!
//! The release exe is a GUI program, so redirect its output to see it.

use crate::app::fmt_hz;
use crate::dsp::resampler::Channelizer;
use crate::settings::{SourceConfig, SourceKind};
use crate::ui::freq::parse_frequency;
use crate::{adsb, ais, home, ism, pager, remote, sensor, slow, sonde, source, zigbee};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

/// Runs if the arguments ask for it. Returns true if so (the app then exits).
pub fn run(args: &[String]) -> bool {
    if !args.iter().any(|a| a == "--decode") {
        return false;
    }
    if let Err(e) = decode(args) {
        println!("ERROR: {e}");
    }
    let _ = std::io::stdout().flush();
    true
}

/// Where the blocks go.
enum Decoder {
    Adsb(adsb::Receiver, adsb::AdsbStatus),
    Ais(Box<ais::Receiver>),
    Home(home::Receiver, home::HomeStatus),
    Pager { channel: Channelizer, rx: pager::Receiver, last: pager::PagerStatus },
    Slow { center: f64, rx: Box<slow::Receiver>, next: u64, eye: slow::eye::EyeConfig },
    Remote { offset: f64, freq: f64, rx: remote::Receiver, last: remote::RemoteStatus },
    Ism(ism::Receiver),
    Zigbee(Box<zigbee::Decoder>),
    Balloon(sonde::Receiver),
    Sensor { offset: f64, freq: f64, rx: sensor::Receiver, last: sensor::SensorStatus },
}

fn decode(args: &[String]) -> Result<(), String> {
    let flag = |n: &str| args.iter().any(|a| a == n);
    let value = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).map(|s| s.as_str());
    let num = |n: &str, def: f64| value(n).map_or(Ok(def), |v| v.parse::<f64>().map_err(|_| format!("{n}: \"{v}\" is not a number")));
    let what = value("--decode").unwrap_or("");
    if !["adsb", "ais", "pager", "home", "remote", "sensor", "ism", "zigbee", "balloon", "slow"].contains(&what) {
        return Err("--decode needs adsb, ais, pager, home, remote, sensor, ism, zigbee, balloon or slow".into());
    }
    let is_adsb = what == "adsb";
    let is_ais = what == "ais";
    let is_remote = what == "remote";
    let is_slow = what == "slow";
    let is_sensor = what == "sensor";
    let is_home = what == "home";
    let is_ism = what == "ism";
    let is_zigbee = what == "zigbee";
    let channel = num("--channel", zigbee::ALL as f64)? as u8;
    if channel != zigbee::ALL && !zigbee::CHANNELS.contains(&channel) {
        return Err("--channel needs 11 to 26".into());
    }
    let is_balloon = what == "balloon";
    let freq = match value("--freq") {
        _ if is_zigbee => zigbee::tune(channel, 0),
        Some(f) => parse_frequency(f).ok_or("--freq: not a frequency")?,
        None if is_adsb => adsb::FREQ,
        None if is_ais => ais::FREQ,
        None if is_remote => remote::CHANNELS[0].1,
        None if is_sensor => sensor::CHANNELS[0].1,
        None if is_home => home::FREQ,
        None if is_ism => ism::BANDS[0].1,
        None if is_balloon && flag("--hackrf") => sonde::ALL,
        None if is_balloon => sonde::PARTS[0],
        None if is_slow => slow::PRESETS[0].1,
        None => pager::CHANNELS[0].1,
    };
    let kind = if value("--file").is_some() {
        SourceKind::File
    } else if value("--web").is_some() {
        SourceKind::Kiwi
    } else if flag("--hackrf") {
        SourceKind::HackRf
    } else {
        SourceKind::RtlSdr
    };
    let mut cfg = SourceConfig {
        kind,
        // pagers: keep the receiver's own carrier out of the channel
        frequency: if is_slow { freq + 3_000 } else if is_adsb || is_ais || is_home || is_remote || is_sensor || is_ism || is_zigbee || is_balloon { freq } else { freq - 300_000 },
        sample_rate: match (kind, is_adsb || is_home || is_ism) {
            (SourceKind::HackRf, _) if is_zigbee => zigbee::RATE,
            (SourceKind::HackRf, _) if is_balloon => sonde::RATE_ALL,
            (SourceKind::HackRf, true) => 4_000_000,
            (SourceKind::RtlSdr | SourceKind::RtlTcp, _) if is_ais => 1_024_000,
            (SourceKind::HackRf, false) if !is_remote && !is_sensor => 2_000_000,
            (SourceKind::Kiwi, _) => 12_000,
            _ => 2_400_000,
        },
        kiwi_address: value("--web").unwrap_or("").into(),
        kiwi_agc: false,
        ppm: num("--ppm", 0.0)? as i32,
        rtl_gain: (num("--gain", if is_adsb { 49.6 } else if is_ais { 38.6 } else if is_balloon { 49.6 } else { 28.0 })? * 10.0).round() as i32,
        hackrf_amp: flag("--amp"),
        hackrf_lna: num("--lna", if is_home || is_ism { 24.0 } else if is_balloon { 40.0 } else { 32.0 })? as u32,
        hackrf_vga: num("--vga", if is_balloon { 24.0 } else { 30.0 })? as u32,
        ..Default::default()
    };
    if let Some(path) = value("--file") {
        let (f, r, fmt) = source::file::parse_file_name(path);
        cfg.file_path = path.into();
        cfg.frequency = f.ok_or("the file name must hold the frequency, like …_1090000000Hz_…")?;
        cfg.sample_rate = r.ok_or("the file name must hold the sample rate, like …_2400000sps…")?;
        cfg.file_format = fmt.ok_or("unknown file format")?;
    }
    if is_slow && (kind != SourceKind::File) && kind != SourceKind::Kiwi {
        cfg.frequency = freq + 300_000;
    }
    // a web receiver decides its rate itself
    let mut opened = if kind == SourceKind::File { None } else { Some(source::open(&cfg)?) };
    let rate = opened.as_ref().map_or(cfg.sample_rate, |s| s.rate().unwrap_or(cfg.sample_rate));
    let mut dec = if is_adsb {
        Decoder::Adsb(adsb::Receiver::new(rate), Default::default())
    } else if is_ais {
        if !ais::Receiver::in_band(rate as f64, cfg.frequency as f64) {
            return Err("162 MHz and 37.5 kHz to either side must be in the received band".into());
        }
        Decoder::Ais(Box::new(ais::Receiver::new(rate, cfg.frequency as f64)))
    } else if is_slow {
        let eye = eye_config(value("--eye").unwrap_or_default(), value("--shape").unwrap_or_default(), num("--baud", 1.0)?, num("--symbols", 100.0)?, !flag("--no-filter"))?;
        let c = slow::SlowConfig {
            freq,
            offset: num("--offset", 0.0)?,
            width: num("--width", 1.0)?.clamp(0.1, 50.0),
            track: flag("--track"),
            track_s: num("--time", 30.0)?.clamp(5.0, 300.0),
            capture: num("--capture", 5.0)?.clamp(0.1, 50.0),
            ..Default::default()
        };
        Decoder::Slow { center: cfg.frequency as f64, rx: Box::new(slow::Receiver::new(rate, c)), next: 10, eye }
    } else if is_remote {
        Decoder::Remote { offset: freq as f64 - cfg.frequency as f64, freq: freq as f64, rx: Default::default(), last: Default::default() }
    } else if is_sensor {
        Decoder::Sensor { offset: freq as f64 - cfg.frequency as f64, freq: freq as f64, rx: Default::default(), last: Default::default() }
    } else if is_balloon {
        Decoder::Balloon(sonde::Receiver::new(rate, cfg.frequency as f64))
    } else if is_ism {
        Decoder::Ism(ism::Receiver::new(rate, cfg.frequency as f64))
    } else if is_zigbee {
        Decoder::Zigbee(Box::default())
    } else if is_home {
        Decoder::Home(home::Receiver::new(rate), Default::default())
    } else {
        let mut channel = Channelizer::new(rate as f64, pager::fsk::RATE, 10_000.0);
        channel.set_offset(freq as f64 - cfg.frequency as f64);
        Decoder::Pager { channel, rx: pager::Receiver::new(), last: Default::default() }
    };
    let list = flag("--list");
    if let Decoder::Adsb(rx, _) = &mut dec {
        rx.keep_messages = list;
    }
    if let Decoder::Ais(rx) = &mut dec {
        rx.keep_messages = list;
    }
    if let Decoder::Balloon(rx) = &mut dec {
        rx.list = list.then(Vec::new);
    }
    println!("{} at {}, {:.3} Msps", if is_adsb { "ADS-B" } else if is_ais { "Ships" } else if is_home { "Smart home" } else if is_remote { "Remotes" } else if is_sensor { "Sensors" } else if is_ism { "Everything" } else if is_zigbee { "Zigbee and Thread" } else if is_balloon { "Weather balloons" } else if is_slow { "Slow signals" } else { "Pager" }, fmt_hz(if is_home || is_ism || is_zigbee || is_balloon { cfg.frequency } else { freq } as f64), rate as f64 / 1e6);

    let (mut busy, mut samples_in) = (0.0, 0u64);
    let (mut clipped, mut power) = (0u64, 0.0f64);
    let mut feed = |x: &[crate::dsp::C32], center: f64, jumped: bool| {
        let t = Instant::now();
        match &mut dec {
            Decoder::Adsb(rx, last) => {
                if let Some(s) = rx.process(x) {
                    *last = s;
                }
                for m in rx.list.drain(..) {
                    println!("*{};", m.iter().map(|b| format!("{b:02x}")).collect::<String>());
                }
            }
            Decoder::Ais(rx) => {
                rx.process(x);
                for m in rx.list.drain(..) {
                    println!("{m}");
                }
            }
            Decoder::Home(rx, last) => {
                if let Some(s) = rx.process(x, center) {
                    *last = s;
                }
            }
            Decoder::Ism(rx) => {
                rx.process(x);
            }
            Decoder::Zigbee(rx) => {
                if jumped {
                    rx.gap();
                }
                rx.process(x, rate, center);
            }
            Decoder::Balloon(rx) => {
                rx.process(x);
                for (t, f, r) in rx.list.iter_mut().flat_map(|l| l.drain(..)) {
                    println!("{t:7.1} s  {:.4} MHz  {}", f / 1e6, balloon_line(&r));
                }
            }
            Decoder::Pager { channel, rx, last } => {
                let mut bb = Vec::new();
                channel.process(x, &mut bb);
                if let Some(s) = rx.process(&bb) {
                    *last = s;
                }
            }
            Decoder::Slow { center, rx, next, eye } => {
                rx.process(x, rate, *center);
                if (samples_in + x.len() as u64) / rate as u64 >= *next {
                    slow_report(freq, *next, &rx.status(false));
                    if eye.on {
                        eye_report(&rx.eye_now(eye));
                    }
                    *next += 10;
                }
            }
            Decoder::Remote { offset, freq, rx, last } => {
                if let Some(s) = rx.process(x, rate as f64, *freq, *offset) {
                    *last = s;
                }
            }
            Decoder::Sensor { offset, freq, rx, last } => {
                if let Some(s) = rx.process(x, rate as f64, *freq, *offset) {
                    if list {
                        sensor_news(last, &s);
                    }
                    *last = s;
                }
            }
        }
        busy += t.elapsed().as_secs_f64();
        samples_in += x.len() as u64;
        clipped += x.iter().filter(|c| c.re.abs().max(c.im.abs()) > 0.985).count() as u64;
        power += x.iter().map(|c| c.norm_sqr() as f64).sum::<f64>();
    };

    if kind == SourceKind::File {
        // not through `source`: that plays in real time
        let mut f = std::fs::File::open(&cfg.file_path).map_err(|e| format!("{}: {e}", cfg.file_path))?;
        let block = rate as usize / 20 * cfg.file_format.bytes_per_sample();
        loop {
            let mut raw = Vec::new();
            Read::by_ref(&mut f).take(block as u64).read_to_end(&mut raw).map_err(|e| e.to_string())?;
            if raw.is_empty() {
                break;
            }
            let mut x = Vec::new();
            source::convert(cfg.file_format, &raw, &mut x);
            feed(&x, cfg.frequency as f64, false);
        }
    } else {
        let mut out = match value("--record") {
            Some(p) => Some(std::io::BufWriter::new(std::fs::File::create(p).map_err(|e| format!("{p}: {e}"))?)),
            None => None,
        };
        let mut src = opened.take().ok_or("no receiver")?;
        // A thread in between always takes the samples, and drops them when the decoder falls behind. Otherwise the
        // driver's thread waits for room in the queue, while this one waits for the driver to retune or to stop.
        let (tx, from) = crossbeam_channel::bounded::<source::IqBlock>(64);
        let (to, rx) = crossbeam_channel::bounded(64);
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let count = dropped.clone();
        std::thread::spawn(move || {
            let mut lost = false;
            for mut b in from {
                b.jumped |= lost;
                lost = to.try_send(b).is_err();
                count.fetch_add(lost as u64, std::sync::atomic::Ordering::Relaxed);
            }
        });
        src.start(tx)?;
        println!("{}", src.description());
        let began = Instant::now();
        let end = began + Duration::from_secs_f64(num("--seconds", 30.0)?);
        while Instant::now() < end {
            let b = rx.recv_timeout(Duration::from_secs(3)).map_err(|_| "no samples from the receiver")?;
            if let Some(f) = &mut out {
                f.write_all(&b.raw).map_err(|e| e.to_string())?;
            }
            feed(&b.samples, b.frequency as f64, b.jumped);
            // all channels in turn: two seconds on each four
            let want = zigbee::tune(channel, began.elapsed().as_secs() as usize / 2);
            if is_zigbee && cfg.frequency != want {
                cfg.frequency = want;
                src.apply(&cfg)?;
            }
        }
        let n = dropped.load(std::sync::atomic::Ordering::Relaxed);
        src.stop();
        if n > 0 {
            println!("{n} blocks of samples were lost: the computer is too slow for this");
        }
    }

    let secs = samples_in as f64 / rate as f64;
    println!(
        "{secs:.1} s of signal, mean level {:.1} dBFS, {:.3} % clipped, decoding took {:.1} % of real time",
        10.0 * (power / samples_in.max(1) as f64).max(1e-12).log10(),
        clipped as f64 * 100.0 / samples_in.max(1) as f64,
        busy / secs.max(1e-3) * 100.0
    );
    if let Decoder::Ism(rx) = dec {
        ism_report(&rx.finish(), list);
        return Ok(());
    }
    match &mut dec {
        Decoder::Ism(_) => {}
        Decoder::Zigbee(rx) => zigbee_report(&rx.snapshot(), list, flag("--show-addresses")),
        Decoder::Adsb(rx, _) => adsb_report(&rx.status()),
        Decoder::Ais(rx) => ais_report(&rx.status()),
        Decoder::Balloon(rx) => balloon_report(&rx.status()),
        Decoder::Home(_, last) => home_report(last, list, flag("--show-addresses"), flag("--headers")),
        Decoder::Slow { .. } => {}
        Decoder::Pager { last, .. } => pager_report(last, flag("--show-text")),
        Decoder::Remote { last, .. } => remote_report(last, flag("--show-text")),
        Decoder::Sensor { last, .. } => sensor_report(last, flag("--show-text")),
    }
    Ok(())
}

/// `--eye qpsk --baud 0.5 --shape rrc:0.35`
fn eye_config(kind: &str, shape: &str, baud: f64, symbols: f64, filter: bool) -> Result<slow::eye::EyeConfig, String> {
    use slow::eye::{BAUDS, EyeConfig, Kind, Shape};
    let mut c = EyeConfig { filter, baud: baud.clamp(*BAUDS.start(), *BAUDS.end()), symbols: symbols.clamp(20.0, 800.0) as usize, ..Default::default() };
    if kind.is_empty() {
        return Ok(c);
    }
    c.on = true;
    c.kind = Kind::parse(kind).ok_or("--eye needs 2fsk, 4fsk, 2ask, 4ask, 2pm, 4pm, bpsk, qpsk, 8psk, dbpsk, dqpsk or d8psk")?;
    let (name, amount) = shape.split_once(':').unwrap_or((shape, ""));
    c.shape = match name {
        "" | "none" => Shape::Hard,
        "gauss" => Shape::Gauss,
        "rrc" => Shape::RootRaised,
        "rc" => Shape::Raised,
        _ => return Err("--shape needs none, gauss:BT, rrc:ROLLOFF or rc:ROLLOFF".into()),
    };
    if !amount.is_empty() {
        let v: f64 = amount.parse().map_err(|_| "--shape needs a number after the colon")?;
        if c.shape == Shape::Gauss { c.bt = v.clamp(0.2, 2.0) } else { c.rolloff = v.clamp(0.05, 1.0) }
    }
    Ok(c)
}

fn eye_report(e: &slow::eye::Eye) {
    let levels: Vec<String> = e.levels.iter().map(|l| format!("{l:.3}")).collect();
    println!(
        "        eye: {}  {} symbols at {:.5} Bd  opening {:.0} %  SNR {:.1} dB  centre {:+.4} Hz  drift {:+.3} Hz/min  levels {}  counts {:?}",
        if e.found { "open  " } else { "nothing sure" },
        e.symbols,
        e.baud,
        e.opening * 100.0,
        e.snr_db,
        e.offset,
        e.drift,
        if levels.is_empty() { "-".into() } else { levels.join(" ") },
        e.counts
    );
}

fn slow_report(freq: u64, at: u64, s: &slow::SlowStatus) {
    let phase = s.phase_rms.map_or(String::new(), |p| format!("  phase unrest {p:.0} deg"));
    match s.line {
        Some(l) => println!(
            "{at:5} s  {:.4} Hz ({:+.4})  {:6.1} dBFS  SNR {:4.1} dB  drift {}{phase}",
            freq as f64 + l.offset,
            l.offset,
            l.level_db,
            l.snr_db,
            l.drift.map_or("-".into(), |d| format!("{d:+.3} Hz/min"))
        ),
        None => println!("{at:5} s  no line{phase}"),
    }
}

fn adsb_report(s: &adsb::AdsbStatus) {
    println!("{} messages ({} repaired) from {} aircraft, noise {:.1} dBFS", s.messages, s.repaired, s.aircraft.len(), s.noise_db);
    for (k, n) in &s.kinds {
        println!("  {n:6} {k}");
    }
    println!("address  callsign  altitude  speed  track  squawk  position            level  messages");
    for a in &s.aircraft {
        println!(
            "{:06X}   {:8}  {:>8}  {:>5}  {:>5}  {:>6}  {:18}  {:5.1}  {}",
            a.icao,
            a.callsign,
            if a.on_ground { "ground".into() } else { a.alt_ft.map_or("-".into(), |v| v.to_string()) },
            a.speed_kt.map_or("-".into(), |v| format!("{v:.0}")),
            a.heading.map_or("-".into(), |v| format!("{v:.0}")),
            a.squawk.map_or("-".into(), |v| format!("{v:04}")),
            a.position.map_or("-".into(), |p| format!("{:.4} {:.4}", p.0, p.1)),
            a.level_db,
            a.messages
        );
    }
}

fn ais_report(s: &ais::AisStatus) {
    println!("{} messages ({} on channel A, {} on B) from {} senders, noise {:.1} dBFS", s.messages, s.channels[0], s.channels[1], s.stations.len(), s.noise_db);
    for (k, n) in &s.kinds {
        println!("  {n:6} {k}");
    }
    if let Some(p) = s.tuning_error_ppm() {
        println!("all senders together are {p:+.1} ppm beside their frequency");
    }
    println!("number     name                  kind              speed  course  position             level  messages");
    for a in &s.stations {
        println!(
            "{:09}  {:20}  {:16}  {:>5}  {:>6}  {:19}  {:5.1}  {}",
            a.mmsi,
            a.said.name.as_deref().unwrap_or("-"),
            a.kind.name(),
            a.said.speed_kt.map_or("-".into(), |v| format!("{v:.1}")),
            a.said.course.map_or("-".into(), |v| format!("{v:.0}")),
            a.said.place.map_or("-".into(), |p| format!("{:.4} {:.4}", p.0, p.1)),
            a.level_db,
            a.messages
        );
    }
}

/// What a balloon says, in a line.
fn balloon_line(r: &sonde::Report) -> String {
    let or = |v: Option<f64>, digits: usize, unit: &str| v.map_or("-".into(), |v| format!("{v:.digits$} {unit}"));
    format!(
        "{} {:10}  {}  {}  climb {}  wind {} to {}  {}  {}",
        r.model,
        if r.serial.is_empty() { "?" } else { &r.serial },
        r.time.map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string()).or(r.clock.map(|t| t.format("%H:%M:%S").to_string())).unwrap_or("-".into()),
        r.position.map_or("no position".into(), |p| format!("{:.5} {:.5} {:.0} m", p.0, p.1, p.2)),
        or(r.climb, 1, "m/s"),
        or(r.speed, 1, "m/s"),
        or(r.heading, 0, "°"),
        or(r.measured.temperature, 1, "°C"),
        or(r.measured.humidity, 0, "%"),
    )
}

fn balloon_report(s: &sonde::SondeStatus) {
    println!("{} balloons", s.sondes.len());
    for b in &s.sondes {
        println!("{:.4} MHz  {:4.1} dB  {} messages  {}", b.freq / 1e6, b.snr_db, b.frames, balloon_line(&b.now));
    }
    if !s.unknown.is_empty() {
        println!("signals that are no balloon (yet): {} MHz", s.unknown.iter().map(|f| format!("{:.3}", f / 1e6)).collect::<Vec<_>>().join(", "));
    }
}

fn home_report(s: &home::HomeStatus, list: bool, show: bool, headers: bool) {
    for c in &s.channels {
        println!(
            "{:12} {:.3} MHz: {} frames, {} with errors, {:.2} s on the air, noise {:.1} dBFS{}",
            c.name,
            c.freq / 1e6,
            c.frames,
            c.broken,
            c.airtime,
            c.noise_db,
            if c.in_band { "" } else { "  NOT IN THE BAND" }
        );
    }
    // A, B, … in the order of the list
    let networks: Vec<_> = s.devices.iter().map(|d| (d.device.system, d.device.network)).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    let name = |system, network, address| {
        let d = home::Device { system, network, address };
        let n = networks.iter().position(|x| *x == (system, network)).unwrap_or(0) + 1;
        if show {
            return format!("{:08X}/{}", network, d.address_text());
        }
        match s.devices.binary_search_by(|x| x.device.cmp(&d)) {
            Ok(i) => format!("network {n} device {}", i + 1),
            _ => format!("network {n}"),
        }
    };
    println!("{} devices (frames, messages, repeated, confirmed of asked, SNR)", s.devices.len());
    for d in &s.devices {
        println!(
            "  {:6} {:32} {:5} {:5} {:4} {:4}/{:<4} {:5.1} dB{}",
            d.device.system.name(),
            name(d.device.system, d.device.network, d.device.address),
            d.frames,
            d.messages,
            d.repeats,
            d.confirmed,
            d.asked,
            d.snr_db,
            match (d.last, d.listens) {
                (None, _) => "  never heard, only spoken to".into(),
                (_, Some(s)) => format!("  listens every {s:.2} s"),
                _ => String::new(),
            }
        );
    }
    if list {
        for p in s.packets.iter().rev() {
            let to = match p.to {
                home::To::One(a) => name(p.system, p.network, a),
                other => format!("{other:?}").to_lowercase(),
            };
            println!(
                "{:9.4} s {:6.1} ms  {:6} {:5.1} kbit/s  {} -> {to}  {}{}{}{}{} {} bytes, {:.0} dB, {:+.1} kHz, dev {:.1} kHz",
                p.start,
                p.airtime * 1e3,
                p.system.name(),
                p.speed,
                p.from.map_or("unknown".into(), |a| name(p.system, p.network, a)),
                p.kind,
                if p.count > 1 { format!(" x{}", p.count) } else { String::new() },
                if p.secure && p.system != home::System::ZWave { ", encrypted" } else { "" },
                if p.confirmed { ", confirmed" } else { "" },
                if p.repeat { ", repeated" } else { "" },
                p.bytes,
                p.snr_db,
                (p.freq - p.nominal()) / 1e3,
                p.deviation / 1e3
            );
            if headers {
                println!("            {}", p.head.iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(" "));
            }
        }
    }
}

/// Networks, devices and, with `--list`, the packets.
fn zigbee_report(s: &zigbee::ZigbeeStatus, list: bool, show: bool) {
    if !s.rate_ok {
        println!("ERROR: the sample rate must be a multiple of 4 MHz");
    }
    for c in s.channels.iter().filter(|c| c.seconds > 0.0) {
        println!(
            "channel {}: {:.1} s, {} frames, {} with errors, {:.2} % Zigbee, {:.1} % busy, noise {:.1} dBFS",
            c.number,
            c.seconds,
            c.frames,
            c.broken,
            c.airtime * 100.0 / c.seconds,
            c.busy * 100.0 / c.seconds,
            c.noise_db
        );
    }
    let net = |n: u16| if show { format!("{n:04X}") } else { s.networks.iter().position(|x| x.number == n).map_or("-".into(), |i| (i + 1).to_string()) };
    for n in &s.networks {
        println!("network {}: {}, channel {}, {} devices, {} frames, {}, open {:?}", net(n.number), n.family.name(), n.channel, n.devices, n.frames, n.maker.unwrap_or("maker unknown"), n.open);
    }
    let name = |network, address| {
        let d = zigbee::Device { network, address };
        if show { d.address_text() } else { s.devices.binary_search_by(|x| x.device.cmp(&d)).map_or("-".into(), |i| (i + 1).to_string()) }
    };
    println!("network device  frames messages passed repeated confirmed/asked polls  SNR    error     maker, role");
    for d in &s.devices {
        println!(
            "{:>7} {:>6}  {:6} {:8} {:6} {:8} {:5}/{:<5} {:6}  {:4.1} dB {:+5.1} kHz  {}, {}{}",
            net(d.device.network),
            name(d.device.network, d.device.address),
            d.frames,
            d.messages,
            d.relayed,
            d.repeats,
            d.confirmed,
            d.asked,
            d.polls,
            d.snr_db,
            d.offset / 1e3,
            d.maker().unwrap_or("-"),
            d.role(),
            if d.last.is_none() { " never heard, only spoken to" } else { "" }
        );
    }
    if list {
        for p in s.packets.iter().rev() {
            let to = match p.to {
                zigbee::To::One(a) => name(p.network, a),
                other => format!("{other:?}").to_lowercase(),
            };
            println!(
                "{:9.4} s  ch {}  {:8} {:>3}: {:>3} -> {to:7}  {}{}{}{}{}, {} bytes, {:.1} dB, {:+.1} kHz, fit {:.2}",
                p.start,
                p.channel,
                p.family.name(),
                net(p.network),
                p.from.map_or("?".into(), |a| name(p.network, a)),
                p.what,
                if p.secure { ", encrypted" } else { "" },
                if p.confirmed { ", confirmed" } else { "" },
                if p.relays.is_empty() { String::new() } else { format!(", passed on by {}", p.relays.len()) },
                if p.repeats > 0 { format!(", repeated {}", p.repeats) } else { String::new() },
                p.bytes,
                p.snr_db,
                p.offset / 1e3,
                p.fit
            );
        }
    }
}

/// The table of the ISM mode: devices, or every message with `--list`. Without codes, numbers and addresses.
fn ism_report(s: &ism::IsmStatus, list: bool) {
    let rows = if list { ism::messages(s) } else { ism::devices(s) };
    println!("{} {}", rows.len(), if list { "messages, newest first" } else { "devices" });
    for r in rows {
        let (freq, level) = match r.item {
            ism::Item::Press(m) => (m.freq_hz, format!("{:.0} dBFS", m.level_db)),
            ism::Item::Sensor(x) => (x.freq_hz, format!("{:.0} dBFS", x.level_db)),
            ism::Item::Packet(p) => (p.freq, format!("{:.0} dB SNR", p.snr_db)),
            ism::Item::Device(d) => (0.0, format!("{:.0} dB SNR", d.snr_db)),
        };
        let freq = if freq > 0.0 { format!("{:.3} MHz", freq / 1e6) } else { String::new() };
        println!("{:8.2} s  {:10} {:32} x{:<4} {freq:12} {level}", r.at, r.group.name(), r.id.type_name, r.count);
    }
}

fn pager_report(s: &pager::PagerStatus, show: bool) {
    let n = &s.flex;
    println!(
        "FLEX: {} frames ({} baud, {} levels), {} words, {} repaired, {} lost, {} of {} text checksums right, date {:?}, time {:?}",
        n.frames, n.baud, n.levels, n.words, n.repaired, n.lost, n.texts_ok, n.texts, n.date, n.time
    );
    println!("POCSAG: {} batches, {} words, {} repaired, {} lost", s.pocsag_batches, s.pocsag_words, s.pocsag_repaired, s.pocsag_lost);
    println!("{} messages, newest first", s.received);
    for m in &s.messages {
        let text = if show { m.text.clone() } else { format!("({} characters)", m.text.chars().count()) };
        println!(
            "{:8.2} s  {:?} {} {}  to {} pager(s){}  {:?}{}  {text}",
            m.at,
            m.system,
            m.baud,
            m.channel,
            m.to.len(),
            if m.group { " as a group" } else { "" },
            m.kind,
            if m.lost > 0 { " incomplete" } else { "" }
        );
    }
}

fn remote_report(s: &remote::RemoteStatus, show: bool) {
    println!("{} presses, newest first", s.received);
    for m in &s.messages {
        println!(
            "{:8.2} s  {:.3} MHz {:6.1} dBFS {}  {} ({}), {} bits, {} frames, shortest pulse {:.0} us",
            m.at,
            m.freq_hz / 1e6,
            m.level_db,
            if m.fsk { "FSK" } else { "OOK" },
            m.name,
            m.used,
            m.bits,
            m.frames,
            m.short_us
        );
        if show {
            println!(
                "            code {}, serial {}, button {}, counter {}, {}; also fits {:?}",
                m.code_text(),
                m.info.serial.map_or("-".into(), |v| format!("{v:X}")),
                m.info.button,
                m.info.counter.map_or("-".into(), |v| v.to_string()),
                m.info.note,
                m.also
            );
        }
    }
}

/// `--list`: a line for every transmission, and one for signals that no decoder knew. Without numbers.
fn sensor_news(old: &sensor::SensorStatus, new: &sensor::SensorStatus) {
    let heard = |s: &sensor::SensorStatus, x: &sensor::Sensor| {
        s.sensors.iter().find(|o| o.name == x.name && o.reading.id == x.reading.id && o.reading.channel == x.reading.channel).map_or(0, |o| o.heard)
    };
    let mut known = false;
    for x in new.sensors.iter().filter(|x| new.now - x.last < 1.5) {
        known = true;
        if heard(old, x) != x.heard {
            println!("{:8.2} s  {:.3} MHz {:6.1} dBFS  {}", x.last, x.freq_hz / 1e6, x.level_db, x.name);
        }
    }
    if !known && !new.signals.is_empty() {
        let at: Vec<_> = new.signals.iter().map(|f| format!("{:.3}", f / 1e6)).collect();
        println!("{:8.2} s  {} MHz: unknown signal", new.now, at.join(", "));
    }
}

fn sensor_report(s: &sensor::SensorStatus, show: bool) {
    println!("{} transmissions, last heard first", s.received);
    for x in &s.sensors {
        let r = &x.reading;
        // the number of a tyre sensor belongs to one car
        let hide = x.kind == sensor::Kind::Tyre && !show;
        println!(
            "{:8.2} s  {:.3} MHz {:6.1} dBFS {}  {} ({}), heard {}, {} right bits, number {}{}{}{}",
            x.last,
            x.freq_hz / 1e6,
            x.level_db,
            if x.fsk { "FSK" } else { "OOK" },
            x.name,
            x.used,
            x.heard,
            r.check,
            if hide { "hidden".into() } else { r.id.map_or("-".into(), |v| format!("{v:X}")) },
            r.channel.map_or(String::new(), |c| format!(", channel {c}")),
            r.values().iter().map(|(what, v)| format!(", {what} {v}")).collect::<String>(),
            if x.also.is_empty() { String::new() } else { format!("; also fits {:?}", x.also) }
        );
    }
}
