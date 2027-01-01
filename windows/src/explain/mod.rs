//! Takes signals apart for the Microscope, step by step, the way the decoders do it.
//!
//! ```text
//!  frozen signal ─┐                                      ┌─ Story: "Aircraft position"
//!                 ├─▶ the mode's own decoder, on a copy ─┤    Page 1: pictures, a sentence or two
//!  example ───────┘   (keeping what it sees on the way)  │    Page 2: ...
//!  (computed)                                            └─ Story ...
//! ```
//!
//! There is a file for each kind of signal. It makes [`Story`]s: what there is to see, as plain data.
//! `ui::microscope::story` draws them all in the same way. So the texts and pictures can be tested
//! without a screen.
//!
//! Rules for all of them:
//! * What is shown was measured by the decoder on these samples. Only the examples' contents are
//!   made up.
//! * Contents are shown only where the mode itself shows them. Everything else is "not shown".
//! * Whatever could tell who somebody is goes through [`secret`], so that a switch can hide it for
//!   screenshots.

pub mod adsb;
pub mod ais;
pub mod arrow;
pub mod balloon;
pub mod bluetooth;
pub mod catv;
pub mod dab;
pub mod dsss;
pub mod fsk;
pub mod ism;
pub mod mac;
pub mod noise;
pub mod pager;
pub mod slow;
pub mod zigbee;

use crate::dsp::C32;
use crate::freeze::Frozen;
use crate::settings::Mode;
use crate::slow::SlowConfig;
use crate::dsp::lab::LabParams;
use eframe::egui::Color32;

// The colours of the pictures.
pub const TEXT: Color32 = Color32::from_gray(175);
pub const BRIGHT: Color32 = Color32::from_gray(235);
pub const POINT: Color32 = Color32::from_rgb(120, 200, 255);
pub const SECOND: Color32 = Color32::from_rgb(242, 190, 70);
pub const GOOD: Color32 = Color32::from_rgb(70, 190, 110);
pub const BAD: Color32 = Color32::from_rgb(235, 95, 85);

/// Colours of a signal's parts and of a message's fields, in order.
pub const PART_COLORS: [Color32; 6] = [
    Color32::from_rgb(226, 140, 50),
    Color32::from_rgb(40, 170, 150),
    Color32::from_rgb(170, 110, 230),
    Color32::from_rgb(70, 130, 235),
    Color32::from_rgb(220, 90, 120),
    Color32::from_rgb(130, 170, 60),
];

pub fn part_color(i: usize) -> Color32 {
    PART_COLORS[i % PART_COLORS.len()]
}

/// One thing found in the signal, taken apart.
#[derive(Clone, Debug, Default)]
pub struct Story {
    /// what it is, for the list
    pub name: String,
    /// the main thing it says, for the list
    pub says: String,
    /// where it starts in the signal, seconds
    pub at: f64,
    /// how far above the noise, dB
    pub strength_db: Option<f32>,
    /// did it arrive whole?
    pub complete: bool,
    pub strip: Strip,
    pub pages: Vec<Page>,
}

/// The signal's strength over time with its parts, shown on top of every page.
#[derive(Clone, Debug, Default)]
pub struct Strip {
    /// from `from` to `to`, in `unit`; 0 is where the signal starts
    pub level: Vec<f32>,
    pub from: f32,
    pub to: f32,
    pub unit: &'static str,
    pub parts: Vec<Part>,
    /// it goes on beyond what is shown, until here
    pub until: Option<f32>,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub name: &'static str,
    pub from: f32,
    pub to: f32,
}

impl Strip {
    /// Strength of `x`, whose first sample is at `from`. `per_unit`: samples per unit of time.
    pub fn new(x: &[C32], from: f32, per_unit: f32, unit: &'static str, parts: &[(&'static str, f32, f32)]) -> Self {
        // as many points as a wide window has pixels
        let n = x.len().div_ceil(1200).max(1);
        Self {
            level: x.chunks(n).map(|c| power(c).sqrt()).collect(),
            from,
            to: from + x.len() as f32 / per_unit,
            unit,
            parts: parts.iter().map(|&(name, from, to)| Part { name, from, to }).collect(),
            until: None,
        }
    }
}

/// One step of the decoding.
#[derive(Clone, Debug, Default)]
pub struct Page {
    pub title: &'static str,
    /// which of the strip's parts it is about; None = all of it
    pub part: Option<usize>,
    /// one below the title, or two side by side
    pub pictures: Vec<Picture>,
    /// for everybody
    pub short: String,
    /// for the curious; ends with links to the source code of this step's decoder, see [`source`]
    pub curious: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub title: String,
    pub what: Drawn,
}

pub fn picture(title: impl Into<String>, what: Drawn) -> Picture {
    Picture { title: title.into(), what }
}

#[derive(Clone, Debug)]
pub enum Drawn {
    Graph(Graph),
    Dots(Dots),
    /// uses the whole width
    Motion(Motion),
    Cells(Cells),
    Rows(Vec<Row>),
    /// uses the whole width
    Message(Message),
    Image(Image),
}

/// Curves over a common axis.
#[derive(Clone, Debug, Default)]
pub struct Graph {
    pub lines: Vec<Line>,
    /// bottom and top
    pub lo: f32,
    pub hi: f32,
    /// what the left and right ends stand for, and in what
    pub x: (f32, f32),
    pub x_unit: &'static str,
    pub y_unit: &'static str,
    /// upright lines at some place, with a word
    pub marks: Vec<(f32, String)>,
    /// level lines
    pub levels: Vec<(f32, String, Color32)>,
    /// coloured stretches: from, to, word
    pub spans: Vec<(f32, f32, String, Color32)>,
}

#[derive(Clone, Debug)]
pub struct Line {
    pub y: Vec<f32>,
    pub color: Color32,
    /// shown in a corner if there are several
    pub name: &'static str,
    /// bars from zero instead of a curve
    pub bars: bool,
}

impl Graph {
    /// One curve from `x.0` to `x.1`, with room above and below it.
    pub fn of(y: Vec<f32>, x: (f32, f32), x_unit: &'static str, y_unit: &'static str) -> Self {
        let (lo, hi) = (y.iter()).fold((f32::MAX, f32::MIN), |a, &v| (a.0.min(v), a.1.max(v)));
        let (lo, hi) = if lo > hi { (0.0, 1.0) } else { (lo, hi) };
        let room = ((hi - lo) * 0.08).max(1e-9);
        Self {
            lines: vec![Line { y, color: POINT, name: "", bars: false }],
            lo: lo - room,
            hi: hi + room,
            x,
            x_unit,
            y_unit,
            ..Default::default()
        }
    }
    pub fn range(mut self, lo: f32, hi: f32) -> Self {
        (self.lo, self.hi) = (lo, hi);
        self
    }
    pub fn mark(mut self, x: f32, text: impl Into<String>) -> Self {
        self.marks.push((x, text.into()));
        self
    }
    pub fn level(mut self, y: f32, text: impl Into<String>, color: Color32) -> Self {
        self.levels.push((y, text.into(), color));
        self
    }
    pub fn span(mut self, from: f32, to: f32, text: impl Into<String>, color: Color32) -> Self {
        self.spans.push((from, to, text.into(), color));
        self
    }
    /// Adds a curve over the same axis.
    pub fn and(mut self, y: Vec<f32>, color: Color32, name: &'static str) -> Self {
        self.lines.push(Line { y, color, name, bars: false });
        self
    }
    pub fn named(mut self, name: &'static str) -> Self {
        self.lines[0].name = name;
        self
    }
    pub fn bars(mut self) -> Self {
        self.lines[0].bars = true;
        self
    }
}

/// Points in the I/Q plane, zero in the middle.
#[derive(Clone, Debug, Default)]
pub struct Dots {
    pub dots: Vec<(C32, Color32)>,
    /// where they should be, with what that means
    pub places: Vec<(C32, String)>,
    /// from the middle to the edge
    pub range: f32,
    /// draw them as numbered arrows
    pub arrows: bool,
}

/// An arrow that moves, slowed down, beside curves of the same moments.
#[derive(Clone, Debug, Default)]
pub struct Motion {
    pub arrow: Vec<C32>,
    /// arrows a second
    pub rate: f64,
    /// from the middle to the edge
    pub range: f32,
    /// how many times slower than in reality it moves at first
    pub slow: f32,
    /// they last as long as the arrows, with any number of points
    pub curves: Vec<Curve>,
}

impl Motion {
    pub fn new(arrow: Vec<C32>, rate: f64) -> Self {
        let range = rms(&arrow) * 1.6;
        Self { arrow, rate, range, slow: 1000.0, curves: Vec::new() }
    }
    pub fn seconds(&self) -> f64 {
        self.arrow.len() as f64 / self.rate
    }
}

/// A curve beside a moving arrow.
#[derive(Clone, Debug)]
pub struct Curve {
    pub name: &'static str,
    pub unit: &'static str,
    pub y: Vec<f32>,
    pub lo: f32,
    pub hi: f32,
    pub color: Color32,
    /// words at some moments, seconds
    pub marks: Vec<(f32, String)>,
}

impl Curve {
    pub fn of(name: &'static str, unit: &'static str, y: Vec<f32>, lo: f32, hi: f32, color: Color32) -> Self {
        Self { name, unit, y, lo, hi: hi.max(lo + 1e-9), color, marks: Vec::new() }
    }
    pub fn around_zero(name: &'static str, unit: &'static str, y: Vec<f32>, color: Color32) -> Self {
        let top = y.iter().fold(1e-6f32, |a, v| a.max(v.abs())) * 1.15;
        Self::of(name, unit, y, -top, top, color)
    }
}

/// Short texts in rows, such as bits or bytes.
#[derive(Clone, Debug, Default)]
pub struct Cells {
    pub cells: Vec<(String, Color32)>,
    pub per_row: usize,
}

/// Bits in groups of `group`, `per_row` groups in a row. `color` by bit.
pub fn bits(b: &[bool], group: usize, per_row: usize, color: impl Fn(usize) -> Color32) -> Drawn {
    let cells = (b.chunks(group).enumerate())
        .map(|(i, g)| (g.iter().map(|&b| if b { '1' } else { '0' }).collect(), color(i * group)))
        .collect();
    Drawn::Cells(Cells { cells, per_row })
}

/// "0110": what it is: what it means.
#[derive(Clone, Debug)]
pub struct Row {
    pub code: String,
    pub name: String,
    pub value: String,
}

pub fn row(code: impl Into<String>, name: impl Into<String>, value: impl Into<String>) -> Row {
    Row { code: code.into(), name: name.into(), value: value.into() }
}

/// Bytes and what they mean.
#[derive(Clone, Debug, Default)]
pub struct Message {
    pub bytes: Vec<u8>,
    pub fields: Vec<Field>,
    /// above the bytes, such as "All 60 bytes"
    pub title: String,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub bytes: std::ops::Range<usize>,
    pub name: &'static str,
    pub value: String,
    pub main: bool,
    /// its bytes are never shown
    pub hidden: bool,
    /// its bytes could tell who somebody is
    pub private: bool,
}

/// A picture made of coloured points, such as a waterfall. Top row first.
#[derive(Clone, Debug, Default)]
pub struct Image {
    pub width: usize,
    /// 0 to 1
    pub values: Vec<f32>,
    pub x: (f32, f32),
    pub x_unit: &'static str,
    /// top and bottom
    pub y: (f32, f32),
    pub y_unit: &'static str,
    pub marks: Vec<(f32, String)>,
}

// Characters that cannot be in a text otherwise mark the secret parts of it.
const OPEN: char = '\u{E000}';
const CLOSE: char = '\u{E001}';
// The same for links to the source code.
const LINK: char = '\u{E002}';

/// A signal that is computed instead of received.
pub struct Example {
    pub name: &'static str,
    /// the modes it belongs to
    pub modes: &'static [Mode],
    /// None: the Wi-Fi packet with pages of its own (`ui::microscope::ofdm`)
    pub make: Option<fn() -> Option<Story>>,
}

pub const EXAMPLES: &[Example] = &[
    Example { name: "Wi-Fi of today (802.11a/g)", modes: &[Mode::Wifi], make: None },
    Example { name: "Old Wi-Fi (802.11b)", modes: &[], make: Some(dsss::example) },
    Example { name: "Bluetooth announcement", modes: &[Mode::Bt], make: Some(bluetooth::example) },
    Example { name: "Bluetooth connection (classic)", modes: &[], make: Some(bluetooth::classic_example) },
    Example { name: "Radio station: FM, stereo and RDS", modes: &[Mode::Wfm], make: Some(arrow::station_example) },
    Example { name: "FM: a test tone", modes: &[Mode::Nfm, Mode::Lab], make: Some(arrow::fm_example) },
    Example { name: "AM: a test tone", modes: &[Mode::Am], make: Some(arrow::am_example) },
    Example { name: "Single sideband: two tones", modes: &[Mode::Usb, Mode::Lsb], make: Some(arrow::ssb_example) },
    Example { name: "Morse code", modes: &[Mode::Cw], make: Some(arrow::morse_example) },
    Example { name: "Aircraft (ADS-B)", modes: &[Mode::Adsb], make: Some(adsb::example) },
    Example { name: "Ship (AIS)", modes: &[Mode::Ais], make: Some(ais::example) },
    Example { name: "Pager message (POCSAG)", modes: &[], make: Some(pager::pocsag_example) },
    Example { name: "Pager message (FLEX, as P2000)", modes: &[Mode::Pager], make: Some(pager::flex_example) },
    Example { name: "Weather balloon (Vaisala RS41)", modes: &[Mode::Balloon], make: Some(balloon::rs41_example) },
    Example { name: "Weather balloon (Graw DFM)", modes: &[], make: Some(balloon::dfm_example) },
    Example { name: "Weather balloon (Meteomodem M10)", modes: &[], make: Some(balloon::m10_example) },
    Example { name: "Weather balloon (InterMet iMet)", modes: &[], make: Some(balloon::imet_example) },
    Example { name: "Cable television (DVB-C)", modes: &[Mode::Catv], make: Some(catv::example) },
    Example { name: "Digital radio (DAB+)", modes: &[Mode::Dab], make: Some(dab::example) },
    Example { name: "Time signal (one bit a second)", modes: &[Mode::Slow], make: Some(slow::example) },
    Example { name: "Remote control (433 MHz)", modes: &[Mode::Ism], make: Some(ism::remote_example) },
    Example { name: "Weather sensor (433 MHz)", modes: &[], make: Some(ism::sensor_example) },
    Example { name: "Smart home (868 MHz)", modes: &[], make: Some(ism::home_example) },
    Example { name: "Zigbee lamp (Philips Hue)", modes: &[Mode::Zigbee], make: Some(zigbee::example) },
];

/// What the app was receiving when the signal was frozen.
#[derive(Clone, Debug)]
pub struct Listening {
    pub mode: Mode,
    /// the channel's frequency as displayed, Hz
    pub channel: f64,
    /// the WIFI mode's threshold
    pub threshold_db: f32,
    /// the mode's filter, Hz
    pub width: u32,
    /// the LAB mode's settings
    pub lab: Option<LabParams>,
    /// the SLOW mode's settings
    pub slow: SlowConfig,
}

impl Listening {
    /// With the usual settings of a mode.
    pub fn new(mode: Mode, channel: f64) -> Self {
        Self { mode, channel, threshold_db: 8.0, width: mode.default_width(), lab: None, slow: SlowConfig::default() }
    }
}

/// Can this mode's signal be shown while it runs? These are the ones with a sound: there is always
/// something to see, and it is one thing and not a list.
pub fn live(mode: Mode) -> bool {
    matches!(mode, Mode::Am | Mode::Nfm | Mode::Wfm | Mode::Lsb | Mode::Usb | Mode::Cw | Mode::Lab)
}

/// The example in [`EXAMPLES`] that fits the mode.
pub fn example_of(mode: Mode) -> Option<usize> {
    EXAMPLES.iter().position(|e| e.modes.contains(&mode))
}

/// Can [`find`] take the signals of this mode apart?
pub fn can_find(mode: Mode) -> bool {
    live(mode) || matches!(mode, Mode::Bt | Mode::Adsb | Mode::Ais | Mode::Pager | Mode::Catv | Mode::Dab | Mode::Slow | Mode::Ism | Mode::Zigbee | Mode::Balloon)
}

/// Runs the mode's decoder over a frozen signal. In order of time.
pub fn find(f: &Frozen, l: &Listening) -> Vec<Story> {
    match l.mode {
        Mode::Bt => bluetooth::find(f),
        Mode::Adsb => adsb::find(f),
        Mode::Ais => ais::find(f),
        Mode::Pager => pager::find(f, l.channel),
        Mode::Catv => catv::find(f),
        Mode::Dab => dab::find(f, l.channel),
        Mode::Slow => slow::find(f, &l.slow),
        Mode::Ism => ism::find(f),
        Mode::Zigbee => zigbee::find(f),
        Mode::Balloon => balloon::find(f),
        m if live(m) => arrow::look(f, l).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// What to say when [`find`] came back with nothing.
pub fn nothing_found(mode: Mode) -> &'static str {
    match mode {
        Mode::Bt => {
            "No packets were found. While the BT mode changes channels, the frozen piece is short: choose one channel \
             and try again."
        }
        Mode::Zigbee => "No packets were found. The frozen piece is about a second long: choose the channel of your network, switch a lamp, and freeze right after.",
        Mode::Dab => "No DAB signal was found. Tune in to a channel that plays, and freeze again.",
        Mode::Slow => "There is no line near the filter, or the frozen piece is shorter than 3 seconds. Choose a lower sample rate for longer pieces.",
        Mode::Balloon => "No message of a weather balloon was found. Wait until the table shows one as heard now, and freeze then: each sends about once a second.",
        Mode::Catv => "No channel was found. Lock onto one in the CATV mode first, and then freeze.",
        m if live(m) => "The frozen piece is too short, or the tuned frequency is not in it. Try again in a second.",
        _ => "Nothing was found that the decoder can read. Wait until the mode shows something, and freeze right after.",
    }
}

/// Marks a name, number or address that the "Hide" switch makes unreadable.
pub fn secret(s: impl std::fmt::Display) -> String {
    let s: String = s.to_string().chars().filter(|c| !matches!(*c, OPEN | CLOSE)).collect();
    format!("{OPEN}{s}{CLOSE}")
}

/// Marks a line for the curious that is a link to the source code: `path` from the top of the
/// repository, and the function in it that does the step, such as `Demod::read`.
pub fn source(path: &str, function: &str) -> String {
    format!("{LINK}{path}{LINK}{function}")
}

/// The path and function of a line made by [`source`]. None: an ordinary line.
pub fn source_of(line: &str) -> Option<(&str, &str)> {
    line.strip_prefix(LINK)?.split_once(LINK)
}

/// The text to show: with the secret parts, or with "hidden" in their place.
pub fn reveal(s: &str, hide: bool) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in s.chars() {
        match c {
            OPEN => {
                inside = true;
                if hide {
                    out += "hidden";
                }
            }
            CLOSE => inside = false,
            c if !(inside && hide) => out.push(c),
            _ => {}
        }
    }
    out
}

pub fn power(x: &[C32]) -> f32 {
    x.iter().map(|v| v.norm_sqr()).sum::<f32>() / x.len().max(1) as f32
}

pub fn db(p: f32) -> f32 {
    10.0 * p.max(1e-12).log10()
}

pub fn rms(x: &[C32]) -> f32 {
    power(x).sqrt().max(1e-9)
}

/// Moves `offset` Hz to the middle, keeps what is within `half_width` Hz of it and takes every
/// `step`-th sample. The result starts where `x` starts.
pub fn baseband(x: &[C32], rate: f64, offset: f64, half_width: f64, step: usize) -> Vec<C32> {
    // a low-pass filter: sinc with a Hamming window, three crossings to either side
    let half = (3.0 * rate / (2.0 * half_width)).ceil() as i64;
    let fc = half_width / rate;
    let taps: Vec<f32> = (-half..=half)
        .map(|k| {
            let k = k as f64;
            let sinc = if k == 0.0 { 2.0 * fc } else { (std::f64::consts::TAU * fc * k).sin() / (std::f64::consts::PI * k) };
            (sinc * (0.54 + 0.46 * (std::f64::consts::PI * k / half as f64).cos())) as f32
        })
        .collect();
    let gain: f32 = taps.iter().sum();
    // (the phase as a fraction of a turn, so that it stays exact)
    let turn = |n: usize| C32::from_polar(1.0, (-(n as f64 * offset / rate).fract() * std::f64::consts::TAU) as f32);
    let moved: Vec<C32> = x.iter().enumerate().map(|(n, v)| v * turn(n)).collect();
    (0..x.len())
        .step_by(step.max(1))
        .map(|n| {
            let from = (half - n as i64).max(0) as usize;
            let first = n + from - half as usize;
            taps[from..].iter().zip(&moved[first..]).map(|(t, v)| v * t).sum::<C32>() / gain
        })
        .collect()
}

/// The frequency at every sample, in Hz: how far the arrow turns over `lag` samples.
pub fn frequency(z: &[C32], rate: f32, lag: usize) -> Vec<f32> {
    let k = rate / (std::f32::consts::TAU * lag as f32);
    (0..z.len()).map(|i| if i < lag { 0.0 } else { (z[i] * z[i - lag].conj()).arg() * k }).collect()
}

/// A unit of time that suits a signal.
#[derive(Clone, Copy)]
pub struct Unit {
    pub name: &'static str,
    /// "that took 5 ..."
    pub words: &'static str,
    /// samples in it
    pub samples: f32,
}

impl Unit {
    pub fn us(rate: f64) -> Self {
        Self { name: "µs", words: "millionths of a second", samples: (rate / 1e6) as f32 }
    }
    pub fn ms(rate: f64) -> Self {
        Self { name: "ms", words: "thousandths of a second", samples: (rate / 1e3) as f32 }
    }
}

/// How a signal rises out of the noise. Powers in dB.
pub struct Arrival {
    pub signal_db: f32,
    pub noise_db: f32,
    /// what the app asks for, above the noise. None: it decides otherwise.
    pub threshold_db: Option<f32>,
}

/// The first page about a short signal: it rises out of the noise. `x` has a little from before it.
/// `what`: such as "Wi-Fi packet"; `long`: how long it is.
pub fn arrival(x: &[C32], unit: Unit, what: &str, long: f32, a: &Arrival) -> Page {
    let step = (x.len() / 600).max(1);
    let y: Vec<f32> = x.chunks(step).map(|c| db(power(c))).collect();
    let to = x.len() as f32 / unit.samples;
    // (silence in a computed signal would make the axis endless)
    let bottom = a.noise_db.max(a.signal_db - 70.0) - 6.0;
    let mut g = Graph::of(y, (0.0, to), unit.name, "dB").range(bottom, a.signal_db + 8.0).level(a.noise_db.max(bottom), "noise", TEXT);
    if let Some(t) = a.threshold_db {
        g = g.level(a.noise_db + t, format!("{t:.0} dB above the noise"), SECOND);
    }
    let packet = what.contains("packet");
    Page {
        title: if packet { "A packet arrives" } else { "A signal arrives" },
        part: None,
        pictures: vec![picture("Strength of the signal (dB)", Drawn::Graph(g))],
        short: format!(
            "{} the antenna hears only noise. Then the signal jumps up for {long:.0} {}. That is one {what}. The app cuts \
             it out and looks closer.",
            if packet { "Between packets" } else { "Most of the time" },
            unit.words
        ),
        curious: vec![
            format!("It is {:.0} dB above the noise.", a.signal_db - a.noise_db),
            "The strength is the average power of the samples, in dB below the most that the receiver can take.".into(),
        ],
    }
}

impl Page {
    /// Adds a link to the source code, see [`source`].
    pub fn source(mut self, path: &str, function: &str) -> Self {
        self.curious.push(source(path, function));
        self
    }
}

/// The last page about a Wi-Fi packet. `part`: the strip's part with the message.
pub fn wifi_message(b: &[u8], m: Option<&crate::dsp::wifi::MacInfo>, fcs_ok: bool, part: usize) -> Page {
    let curious = vec![
        "The checksum is a CRC-32 over all bytes before it, the same as in ZIP files and Ethernet.".into(),
        "The message is built the same way in every kind of Wi-Fi, from 1997 until today.".into(),
        "Data packets look alike up to here, but their contents are nearly always encrypted.".into(),
        source("nativewireless/rust/src/wifi.rs", "parse_mac_header"),
    ];
    let title = "Read the message";
    let Some(m) = m else {
        let why = if fcs_ok {
            "it is of a kind that the app doesn't know"
        } else {
            "the checksum at the end doesn't fit, so at least one bit is wrong"
        };
        return Page {
            title,
            part: Some(part),
            pictures: vec![picture("", Drawn::Rows(vec![row("", "bytes", b.len().to_string()), row("", "checksum", if fcs_ok { "correct" } else { "wrong" })]))],
            short: format!("The bits make {} bytes, but {why}. The app doesn't use such a message.", b.len()),
            curious,
        };
    };
    Page {
        title,
        part: Some(part),
        pictures: vec![picture(
            "",
            Drawn::Message(Message {
                bytes: b.to_vec(),
                fields: mac::fields(b, m, b.len(), fcs_ok),
                title: format!("All {} bytes", b.len()),
            }),
        )],
        short: format!(
            "The bits make bytes, and the bytes make a message: {} At the end stands a checksum. It fits, so \
             every bit is right.",
            mac::meaning(m)
        ),
        curious,
    }
}

impl Story {
    /// Every text in it, for the tests.
    #[cfg(test)]
    pub fn texts(&self, hide: bool) -> String {
        let mut all = vec![self.name.clone(), self.says.clone()];
        for p in &self.pages {
            all.extend([p.title.to_string(), p.short.clone()]);
            all.extend(p.curious.iter().cloned());
            for pic in &p.pictures {
                all.push(pic.title.clone());
                match &pic.what {
                    Drawn::Graph(g) => {
                        all.extend(g.marks.iter().map(|m| m.1.clone()));
                        all.extend(g.levels.iter().map(|m| m.1.clone()));
                        all.extend(g.spans.iter().map(|m| m.2.clone()));
                    }
                    Drawn::Dots(d) => all.extend(d.places.iter().map(|p| p.1.clone())),
                    Drawn::Cells(c) => all.push(c.cells.iter().map(|c| c.0.as_str()).collect::<Vec<_>>().join(" ")),
                    Drawn::Rows(r) => all.extend(r.iter().map(|r| format!("{} {} {}", r.code, r.name, r.value))),
                    Drawn::Message(m) => {
                        for f in &m.fields {
                            all.push(format!("{}: {}", f.name, f.value));
                            if !(f.hidden || f.private && hide) {
                                all.push(m.bytes[f.bytes.clone()].iter().map(|b| format!("{b:02X}")).collect());
                            }
                        }
                    }
                    Drawn::Motion(m) => {
                        for c in &m.curves {
                            all.push(c.name.into());
                            all.push(c.marks.iter().map(|m| m.1.as_str()).collect::<Vec<_>>().join(" "));
                        }
                    }
                    Drawn::Image(_) => {}
                }
            }
        }
        all.iter().map(|t| reveal(t, hide) + "\n").collect()
    }

    /// Checks what every story must fulfil.
    #[cfg(test)]
    pub fn check(&self) {
        assert!(!self.pages.is_empty(), "{}", self.name);
        assert!(!self.strip.level.is_empty() && self.strip.to > self.strip.from);
        for p in &self.pages {
            let at = format!("{}, page \"{}\"", self.name, p.title);
            assert!(p.part.is_none_or(|i| i < self.strip.parts.len()), "{at}");
            assert!(!p.short.is_empty() && !p.curious.is_empty(), "{at}");
            check_sources(&p.curious, &at);
            assert!((1..=2).contains(&p.pictures.len()), "{at}");
            for pic in &p.pictures {
                match &pic.what {
                    Drawn::Graph(g) => {
                        assert!(g.hi > g.lo && g.x.1 != g.x.0, "{at}: {}", pic.title);
                        assert!(g.lines.iter().all(|l| !l.y.is_empty() && l.y.iter().all(|v| v.is_finite())), "{at}: {}", pic.title);
                    }
                    Drawn::Dots(d) => assert!(!d.dots.is_empty() && d.range > 0.0, "{at}"),
                    Drawn::Motion(m) => {
                        assert!(m.arrow.len() > 1 && m.range > 0.0 && m.slow >= 1.0 && p.pictures.len() == 1, "{at}");
                        assert!(m.arrow.iter().all(|v| v.re.is_finite() && v.im.is_finite()), "{at}");
                        for c in &m.curves {
                            assert!(!c.y.is_empty() && c.hi > c.lo && c.y.iter().all(|v| v.is_finite()), "{at}: {}", c.name);
                        }
                    }
                    Drawn::Cells(c) => assert!(!c.cells.is_empty() && c.per_row > 0, "{at}"),
                    Drawn::Rows(r) => assert!(!r.is_empty(), "{at}"),
                    Drawn::Message(m) => {
                        for i in 0..m.bytes.len() {
                            let n = m.fields.iter().filter(|f| f.bytes.contains(&i)).count();
                            assert_eq!(n, 1, "{at}: byte {i} is in {n} fields");
                        }
                    }
                    Drawn::Image(i) => assert!(i.width > 0 && i.values.len() % i.width == 0, "{at}"),
                }
            }
        }
    }
}

/// Every page links to the source code, and the files and functions are there.
#[cfg(test)]
pub fn check_sources(curious: &[String], at: &str) {
    let links: Vec<_> = curious.iter().filter_map(|l| source_of(l)).collect();
    assert!(!links.is_empty(), "{at}: no link to the source code");
    for (path, function) in links {
        let text = std::fs::read_to_string(format!("{}/../{path}", env!("CARGO_MANIFEST_DIR"))).unwrap_or_else(|e| panic!("{at}: {path}: {e}"));
        let has = |start: &str| {
            text.match_indices(start).any(|(i, _)| !text[i + start.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        };
        let there = match function.split_once("::") {
            _ if path.ends_with(".cpp") => has(function),
            Some((of, name)) => has(&format!("struct {of}")) && has(&format!("fn {name}")),
            None => has(&format!("fn {function}")),
        };
        assert!(there, "{at}: no {function} in {path}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone in the channel stays, with the right frequency; one beside it goes.
    #[test]
    fn baseband_keeps_the_channel() {
        let tone = |hz: f64| -> Vec<C32> {
            (0..20_000).map(|n| C32::from_polar(1.0, (std::f64::consts::TAU * hz * n as f64 / 1e6) as f32)).collect()
        };
        let y = baseband(&tone(201_000.0), 1e6, 200_000.0, 10_000.0, 20);
        assert_eq!(y.len(), 1000);
        assert!((rms(&y[50..950]) - 1.0).abs() < 0.02);
        let f = frequency(&y, 50_000.0, 1);
        assert!(f[50..950].iter().all(|f| (f - 1000.0).abs() < 5.0));
        let y = baseband(&tone(150_000.0), 1e6, 200_000.0, 10_000.0, 20);
        assert!(rms(&y[50..950]) < 0.01);
    }

    #[test]
    fn secrets_can_be_hidden() {
        let s = format!("a network called \"{}\" on {}", secret("Kitchen"), secret(7));
        assert_eq!(reveal(&s, false), "a network called \"Kitchen\" on 7");
        assert_eq!(reveal(&s, true), "a network called \"hidden\" on hidden");
        // a name can't break out of its marks
        assert_eq!(reveal(&secret("a\u{E001}b"), true), "hidden");
    }
}
