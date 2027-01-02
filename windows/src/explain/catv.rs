//! Inside a channel of the television cable (DVB-C): 256-QAM, error repair, and the packets.
//!
//! ```text
//!  signal ─▶ 6.9 million arrows a second ─▶ 8 bits each ─▶ sorted back ─▶ repaired ─▶ packets of
//!            (undo echoes and drift)                       (interleaver)  (16 spare    188 bytes, a
//!                                                                          bytes)      number on each
//! ```
//!
//! What is inside the packets (film, sound, other people's internet) is never shown.

use super::*;
use crate::catv::fec::{self, Mapper, Mapping, Rs, TsDecoder};
use crate::catv::qam::{self, Decision};
use crate::catv::{self, ts};
use std::time::Instant;

/// So much signal is demodulated, seconds: as much as when the mode locks onto a channel.
const PIECE: f64 = 0.4;
/// Below this is no single-carrier signal, as in the mode (dB).
const RHYTHM: f32 = 8.0;

/// A made-up channel with two stations, one of them encrypted.
pub fn example() -> Option<Story> {
    let (rate, symbols, n) = (20_000_000u32, 6.9e6, 300_000usize);
    let rs = Rs::new();
    let tables = [packet(ts::PID_SDT, &sdt()), packet(ts::PID_PAT, &pat())];
    let packets = (0..((n as f64 / rate as f64 * symbols) as usize + 60) / 204 + 1).map(|p| match p % 8 {
        1 | 5 => tables[p % 8 / 4],
        // video, sound and filling, with nothing inside
        k => {
            let pid = [0x1FFF, 0, 0x101, 0x101, 0x101, 0, 0x201, 0x102][k];
            let mut b: [u8; 188] = std::array::from_fn(|i| (p * 31 + i * i) as u8);
            b[..4].copy_from_slice(&[0x47, (pid >> 8) as u8, pid as u8, 0x10]);
            b
        }
    });
    let points = fec::transmit(packets, 256, Mapping::USUAL_256, &rs);
    let x = qam::transmit(&points, 256, rate as f64, symbols, 3_000.0, 17.0, n);
    // an echo from a socket nearby, and as loud as from a radio
    let echo = C32::new(0.06, -0.05);
    let x: Vec<C32> = (0..n).map(|k| (x[k] + if k < 9 { C32::default() } else { x[k - 9] * echo }) * 0.3).collect();
    find(&Frozen::from_samples(&x, rate, 314e6)).pop()
}

fn section(mut s: Vec<u8>) -> Vec<u8> {
    s[2] = (s.len() + 4 - 3) as u8;
    s.extend(ts::crc32(&s).to_be_bytes());
    s
}

/// The list of the made-up channel's stations.
fn sdt() -> Vec<u8> {
    let mut s = vec![0x42, 0xF0, 0, 0, 42, 0xC1, 0, 0, 0, 42, 0xFF];
    for (id, kind, locked, name) in [(1u8, 0x19, 0u8, "Ether One"), (2, 0x02, 1, "Lark Radio")] {
        let who = "Example cable";
        let d = [&[0x48, (3 + who.len() + name.len()) as u8, kind, who.len() as u8], who.as_bytes(), &[name.len() as u8], name.as_bytes()].concat();
        s.extend([0, id, 0xFC, 0x80 | locked << 4, d.len() as u8]);
        s.extend(d);
    }
    section(s)
}

fn pat() -> Vec<u8> {
    section(vec![0x00, 0xB0, 0, 0, 42, 0xC1, 0, 0, 0, 1, 0xE1, 0x00, 0, 2, 0xE2, 0x00])
}

/// A packet that holds one whole table.
fn packet(pid: u16, table: &[u8]) -> [u8; 188] {
    let mut p = [0xFF; 188];
    p[..5].copy_from_slice(&[0x47, 0x40 | (pid >> 8) as u8, pid as u8, 0x10, 0]);
    p[5..5 + table.len()].copy_from_slice(table);
    p
}

pub fn find(f: &Frozen) -> Vec<Story> {
    let rate = f.tuning.rate as f64;
    let piece = (PIECE * rate) as u64;
    let start = f.len().saturating_sub(piece);
    let x = f.samples(start, f.len());
    let t0 = Instant::now();
    // (it needs some 20 000 symbols to settle)
    if rate < 8e6 || x.len() < 100_000 {
        return Vec::new();
    }
    let q = qam::demodulate(&x, rate, None, true);
    if q.order == 0 || q.rate_line_db < RHYTHM {
        return Vec::new();
    }
    // kept for the pictures: the decoder takes the rest
    let first = q.decisions.len().min(200_000);
    let decided = q.decisions[..first].to_vec();
    let rs = Rs::new();
    let mut mapping = None;
    let (rep, packets) = catv::decode_packets(q, f.tuning.center as u64, &rs, &mut mapping, None, t0);
    let mut parser = ts::TsParser::new();
    packets.iter().for_each(|p| parser.push(p));
    // The names come once in a while: look further back until they are there.
    let mut before = start;
    while mapping.is_some() && !parser.info.is_docsis() && before > 100_000 && parser.info.services.values().all(|s| s.name.is_empty()) {
        let from = before.saturating_sub(piece);
        let (_, more) = catv::analyse_packets(&f.samples(from, before), rate, f.tuning.center as u64, &rs, &mut mapping, None);
        more.iter().for_each(|p| parser.push(p));
        before = from;
    }
    let mut pages = vec![spectrum(&x, rate, &rep), rhythm(&x, rate, &rep), grid(&x, rate, &rep)];
    if let Some((order, map)) = mapping {
        pages.push(points(&decided, order, map));
        pages.push(repair(&decided, order, map, &rs, &rep));
        pages.push(one_packet(&packets));
        pages.push(contents(&parser.info));
    }
    let i = &parser.info;
    let names: Vec<&str> = i.services.values().map(|s| s.name.as_str()).filter(|n| !n.is_empty()).collect();
    vec![Story {
        name: format!("{} at {:.1} MHz", rep.verdict(), f.tuning.center / 1e6),
        says: if i.is_docsis() {
            "internet".into()
        } else if names.is_empty() {
            String::new()
        } else {
            let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
            names[..names.len().min(3)].join(", ") + &more
        },
        at: start as f64 / rate,
        strength_db: None,
        complete: rep.ts_sync,
        strip: Strip::new(&x[..2000], 0.0, (rate / 1e6) as f32, "µs", &[]),
        pages,
    }]
}

/// The channel among its neighbours.
fn spectrum(x: &[C32], rate: f64, rep: &catv::ChannelReport) -> Page {
    const N: usize = 1024;
    let fft = rustfft::FftPlanner::new().plan_fft_forward(N);
    let mut sum = vec![0.0f32; N];
    // some 200 looks, spread over the piece
    let step = (x.len() / 200).max(N);
    for from in (0..x.len() - N + 1).step_by(step) {
        let mut b: Vec<C32> = (x[from..from + N].iter().enumerate())
            .map(|(i, v)| v * (0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / N as f32).cos()))
            .collect();
        fft.process(&mut b);
        for (k, v) in b.iter().enumerate() {
            sum[(k + N / 2) % N] += v.norm_sqr();
        }
    }
    let half = (rate / 2e6) as f32;
    let y: Vec<f32> = sum.iter().map(|&p| db(p)).collect();
    // relative to the channel's own level
    let top = y[N / 2 - 40..N / 2 + 40].iter().sum::<f32>() / 80.0;
    let y: Vec<f32> = y.iter().map(|v| v - top).collect();
    let wide = (rep.symbol_rate * (1.0 + qam::ROLLOFF) / 2e6) as f32;
    let off = (rep.freq_offset / 1e6) as f32;
    let g = Graph::of(y, (-half, half), "MHz", "dB").range(-45.0, 10.0).span(off - wide, off + wide, "this channel", part_color(1));
    Page {
        title: "One channel in the cable",
        part: None,
        pictures: vec![picture("Strength at every frequency (dB)", Drawn::Graph(g))],
        short: "The cable carries dozens of channels side by side. Each is an almost flat block. It looks like noise with sharp \
                edges, because so much is packed into it. The app picks out one of them."
            .into(),
        curious: vec![
            format!("The block is {:.1} MHz wide: {:.3} million symbols a second, and 15 % more for soft edges.", 2.0 * wide, rep.symbol_rate / 1e6),
            format!("Its middle is {:.1} kHz beside the frequency that is tuned in.", rep.freq_offset / 1e3),
            "An old analogue TV picture needed a channel as wide as this for one programme. Now ten or more fit into it.".into(),
            source("windows/src/catv/qam.rs", "estimate_symbol_rate"),
        ],
    }
}

/// The arrow `per` times a symbol, for `symbols` symbols from sample `from` on: filtered as the
/// transmitter wants it and with the frequency put right.
fn shaped(x: &[C32], rate: f64, rep: &catv::ChannelReport, from: f64, symbols: usize, per: f64) -> Vec<C32> {
    let sps = rate / rep.symbol_rate;
    // The filter, finely sampled so that the arrow can also be seen between two samples.
    const FINE: usize = 32;
    let taps = qam::rrc_taps(sps * FINE as f64, qam::ROLLOFF, 8);
    let gain = FINE as f32;
    let mid = (taps.len() / 2) as f64;
    let reach = (8.0 * sps) as i64;
    let turn = std::f64::consts::TAU * rep.freq_offset / rate;
    (0..(symbols as f64 * per) as usize)
        .map(|k| {
            let t = from + k as f64 * sps / per;
            let near = t.round() as i64;
            (near - reach..=near + reach)
                .filter_map(|n| {
                    let v = x.get(usize::try_from(n).ok()?)?;
                    let h = taps.get((mid + (n as f64 - t) * FINE as f64).round() as usize)?;
                    Some(v * C32::from_polar(h * gain, (-turn * n as f64).rem_euclid(std::f64::consts::TAU) as f32))
                })
                .sum()
        })
        .collect()
}

/// Where between two symbols the arrows are to be read, in samples from `from`: the strength goes
/// up and down once a symbol, and is greatest there.
fn best_moment(x: &[C32], rate: f64, rep: &catv::ChannelReport, from: f64) -> f64 {
    let z = shaped(x, rate, rep, from, 500, 8.0);
    let line: C32 = (z.iter().enumerate()).map(|(k, v)| C32::from_polar(v.norm_sqr(), -std::f32::consts::TAU * k as f32 / 8.0)).sum();
    (-line.arg() as f64 / std::f64::consts::TAU).rem_euclid(1.0) * rate / rep.symbol_rate
}

fn rhythm(x: &[C32], rate: f64, rep: &catv::ChannelReport) -> Page {
    // (at three symbols a second it takes 40 seconds to run through)
    let (symbols, per) = (120, 40.0);
    let from = x.len() as f64 / 2.0;
    let from = from + best_moment(x, rate, rep, from) - 0.5 * rate / rep.symbol_rate;
    let z = shaped(x, rate, rep, from, symbols, per);
    let marks: Vec<(f32, String)> = (0..symbols).map(|k| (((k as f64 + 0.5) / rep.symbol_rate) as f32, String::new())).collect();
    let part = |name, color, f: fn(&C32) -> f32| Curve { marks: marks.clone(), ..Curve::around_zero(name, "", z.iter().map(f).collect(), color) };
    let curves = vec![part("To the right (I)", POINT, |v| v.re), part("Upwards (Q)", SECOND, |v| v.im)];
    Page {
        title: "The arrow hurries from point to point",
        part: None,
        pictures: vec![picture(
            "The arrow, slowed down",
            Drawn::Motion(Motion {
                // three symbols a second
                slow: (rep.symbol_rate / 3.0) as f32,
                curves,
                ..Motion::new(z, rep.symbol_rate * per)
            }),
        )],
        short: format!(
            "{:.1} million times a second the arrow has to be at an exact spot. In between it takes any way it likes. The app \
             finds the rhythm and reads the arrow only at those moments (upright lines).",
            rep.symbol_rate / 1e6
        ),
        curious: vec![
            "Both directions are used on their own: how far to the right and how far up. That is called QAM.".into(),
            format!("The rhythm shows in the strength, which rises and falls a little with every symbol. Here it stands out by {:.0} dB.", rep.rate_line_db),
            format!("The clocks of the transmitter and of the receiver differ by {:.1} millionths. The app follows that.", rep.clock_ppm.abs()),
            source("windows/src/catv/qam.rs", "gardner_body"),
        ],
    }
}

fn grid(x: &[C32], rate: f64, rep: &catv::ChannelReport) -> Page {
    let from = x.len() as f64 / 2.0;
    let raw = shaped(x, rate, rep, from + best_moment(x, rate, rep, from), 1500, 1.0);
    let level = rms(&raw);
    let raw = raw.iter().map(|v| (v / level, POINT)).collect();
    // so many that every one of the 256 places is hit
    let skip = (rep.points.len() / 5000).max(1);
    let clean = rep.points.iter().step_by(skip).map(|&v| (v, POINT)).collect();
    let dots = |dots| Drawn::Dots(Dots { dots, range: 1.7, ..Default::default() });
    let side = (rep.order as f64).sqrt() as u32;
    Page {
        title: "Undo what the cable did",
        part: None,
        pictures: vec![picture("As received", dots(raw)), picture("After the repair", dots(clean))],
        short: format!(
            "The tips of the arrows should lie on a grid of {side} by {side} places. On the way, echoes from sockets and splitters, and \
             drifting oscillators, smear them. The app learns the echoes and takes them away. Then the grid appears."
        ),
        curious: vec![
            format!(
                "How well the points sit in their places is called MER. Here it is {:.1} dB; {} places need about {} dB.",
                rep.mer_db,
                rep.order,
                match rep.order {
                    256 => 28,
                    64 => 22,
                    _ => 16,
                }
            ),
            "The app doesn't know what was sent. It starts from what all points have in common, and once most of them are near a place, it learns from the distance to it.".into(),
            source("windows/src/catv/qam.rs", "dd_body"),
        ],
    }
}

/// Arrows become bits.
fn points(decided: &[Decision], order: u32, map: Mapping) -> Page {
    // from the middle, where everything has settled
    let from = decided.len() / 2;
    let some = &decided[from..(from + 13).min(decided.len())];
    let mapper = Mapper::new(order, map);
    let mut values = Vec::new();
    mapper.symbols(some, &mut values);
    let many = fec::bits_per_symbol(order) as usize;
    // the first one is only there to compare the second with
    let bits_: Vec<bool> = values.iter().skip(1).flat_map(|v| (0..many).rev().map(move |b| v >> b & 1 == 1)).collect();
    let scale = qam::grid_scale(order);
    let arrows = some.iter().skip(1).enumerate().map(|(k, d)| (C32::new(d.x as f32, d.y as f32) / scale, part_color(k))).collect();
    Page {
        title: "Every point is a piece of data",
        part: None,
        pictures: vec![
            picture("12 arrows after each other", Drawn::Dots(Dots { dots: arrows, range: 1.6, arrows: true, ..Default::default() })),
            picture(format!("Their bits, {many} each"), super::bits(&bits_, many, 3, |k| part_color(k / many))),
        ],
        short: format!("There are {order} places, so each arrow carries {many} bits at once. Simple Bluetooth sends one bit at a time."),
        curious: vec![
            "Neighbouring places differ in one bit only. So an arrow that lands beside its place spoils one bit, not all.".into(),
            "The app can't tell which way round the grid is: it looks the same after a quarter turn. So the first two bits say how far it turned since the last arrow.".into(),
            source("windows/src/catv/fec.rs", "Mapper::symbols"),
        ],
    }
}

fn repair(decided: &[Decision], order: u32, map: Mapping, rs: &Rs, rep: &catv::ChannelReport) -> Page {
    let mut d = TsDecoder::new(order, map, rs);
    d.repaired = Some(Vec::new());
    d.decode(decided);
    let fixed = d.repaired.take().unwrap_or_default();
    let shown = &fixed[..fixed.len().min(120)];
    // more than 8 can't be counted
    let y = shown.iter().map(|f| f.map_or(10.0, |n| n as f32)).collect();
    let mut g = Graph::of(y, (0.0, shown.len() as f32), "packets", "").range(0.0, 11.0).bars().level(8.0, "the most that can be repaired", SECOND);
    for (k, _) in shown.iter().enumerate().filter(|(_, f)| f.is_none()) {
        g = g.span(k as f32, k as f32 + 1.0, "", BAD);
    }
    let f = &rep.fec;
    Page {
        title: "Repair what is wrong",
        part: None,
        pictures: vec![picture("Wrong bytes in each packet, at first sight", Drawn::Graph(g))],
        short: "Each packet of 188 bytes travels with 16 spare bytes, computed from the others. With them the app finds and repairs up to \
                8 wrong bytes, wherever they are."
            .into(),
        curious: vec![
            format!(
                "In {} packets of this piece, {} were right at once, {} were repaired, and {} stayed broken.",
                f.packets, f.clean, f.corrected, f.failed
            ),
            "A crackle on the line spoils many bytes in a row. So the sender mixes the bytes of 12 packets (interleaving). When the app sorts them back, the damage is spread thinly, and each packet can be repaired.".into(),
            "The repair is called Reed-Solomon; CDs and QR codes use it too.".into(),
            "When packets stay broken the app decides about them again, knowing now what the arrows around them were.".into(),
            source("windows/src/catv/fec.rs", "Rs::decode_erasures"),
        ],
    }
}

/// What the app knows about a packet's number.
fn use_of(pid: u16, i: &ts::TsInfo) -> String {
    match pid {
        ts::PID_PAT => return "table of contents".into(),
        ts::PID_NIT => return "list of the network's channels".into(),
        ts::PID_SDT => return "names of the stations".into(),
        ts::PID_TDT => return "date and time".into(),
        ts::PID_DOCSIS => return "internet".into(),
        ts::PID_NULL => return "filling, nothing in it".into(),
        _ => {}
    }
    for s in i.services.values() {
        let name = if s.name.is_empty() { format!("station {}", s.id) } else { s.name.clone() };
        if s.pmt_pid == pid {
            return format!("{name}: list of its parts");
        }
        if let Some(e) = s.streams.iter().find(|e| e.pid == pid) {
            return format!("{name}: {}", e.kind_name());
        }
    }
    "something else".into()
}

fn one_packet(packets: &[[u8; 188]]) -> Page {
    let pid = |p: &[u8; 188]| u16::from_be_bytes([p[1] & 0x1F, p[2]]);
    let good = |p: &&[u8; 188]| p[1] & 0x80 == 0;
    // the names if they are there: these the mode shows as well
    let p = (packets.iter().filter(good).find(|p| pid(p) == ts::PID_SDT && p[1] & 0x40 != 0))
        .or_else(|| packets.iter().find(good))
        .copied()
        .unwrap_or([0; 188]);
    let (n, table) = (pid(&p), pid(&p) == ts::PID_SDT);
    let field = |bytes, name, value: String, main, hidden| Field { bytes, name, value, main, hidden, private: false };
    let fields = vec![
        field(0..1, "Start", "always 47".into(), false, false),
        field(1..3, "Number", format!("{n} (PID): {}", use_of(n, &ts::TsInfo::default())), true, false),
        field(3..4, "Counter", format!("{}, and {}", p[3] & 15, if p[3] & 0xC0 == 0 { "not encrypted" } else { "encrypted" }), false, false),
        if table {
            field(4..188, "Contents", "a part of the list of stations".into(), true, false)
        } else {
            field(4..188, "Contents", "not shown".into(), false, true)
        },
    ];
    Page {
        title: "A packet",
        part: None,
        pictures: vec![picture("", Drawn::Message(Message { bytes: p.to_vec(), fields, title: "All 188 bytes".into() }))],
        short: "The result is an endless train of packets, all of 188 bytes. A number on each says what it belongs to. A television \
                collects those with the right numbers and ignores the others."
            .into(),
        curious: vec![
            "The first byte is always 47. That is how the app finds out where packets begin.".into(),
            "Satellite and aerial television, and the discs of films, use the same packets. It is called a transport stream.".into(),
            "The app shows the names of the stations, but not the inside of other packets.".into(),
            source("windows/src/catv/fec.rs", "TsDecoder::decode"),
        ],
    }
}

fn contents(i: &ts::TsInfo) -> Page {
    let mut pids: Vec<_> = i.pids.iter().map(|(&p, &n)| (p, n)).collect();
    pids.sort_by_key(|p| std::cmp::Reverse(p.1));
    let all = i.packets.max(1) as f32;
    let parts = pids.iter().take(9).map(|&(p, n)| row(p.to_string(), format!("{:.1} %", 100.0 * n as f32 / all), use_of(p, i))).collect();
    let stations: Vec<Row> = (i.services.values().take(9))
        .map(|s| {
            let name = if s.name.is_empty() { "name not heard yet".to_string() } else { s.name.clone() };
            row(s.id.to_string(), name, format!("{}{}", s.kind_name(), if s.scrambled { ", encrypted" } else { "" }))
        })
        .collect();
    let mut pictures = vec![picture("Packets by number", Drawn::Rows(parts))];
    if !stations.is_empty() {
        pictures.push(picture(format!("Stations ({})", i.services.len()), Drawn::Rows(stations)));
    }
    let mut curious = vec![];
    if !i.network_name.is_empty() {
        curious.push(format!("The network calls itself {}.", secret(&i.network_name)));
    }
    curious.push(format!("{} packets were counted. {} of them were broken.", i.packets, i.errored));
    curious.push(
        "The names come only every second or two, and the frozen piece is about a second long. If they are missing, freeze again.".into(),
    );
    Page {
        title: "What this channel carries",
        part: None,
        pictures,
        short: if i.is_docsis() {
            "This channel carries internet for many homes together. It is encrypted for each of them, and the app doesn't look inside.".into()
        } else {
            "Many stations share one channel. Pictures take most of the packets, sound only a few. Special packets carry lists: \
             which numbers belong to which station, and what the stations are called."
                .into()
        },
        curious,
    }
    .source("windows/src/catv/ts.rs", "TsParser::push")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_channel() {
        let s = example().unwrap();
        s.check();
        assert_eq!(s.pages.len(), 7);
        assert!(s.complete, "{}", s.name);
        assert!(s.name.contains("DVB-C 256-QAM at 314.0 MHz"), "{}", s.name);
        assert_eq!(s.says, "Ether One, Lark Radio");
        let text = s.texts(false);
        for t in ["6.900 million symbols", "radio, encrypted", "3.0 kHz beside", "names of the stations", "0 stayed broken"] {
            assert!(text.contains(t), "{t}: {text}");
        }
        // the noise leaves something to repair, or there would be nothing to see
        assert!(!text.contains(" 0 were repaired"), "{text}");
    }

    /// The arrow's picture is read at the right moments: there it is on the grid.
    #[test]
    fn moments_are_right() {
        let mut rng = noise::Rng(3);
        let mut at = || 2 * (rng.uniform() * 4.0) as i8 - 3;
        let sent: Vec<_> = (0..4000).map(|_| Decision { x: at(), y: at(), q: 255 }).collect();
        let x = qam::transmit(&sent, 16, 20e6, 6.9e6, 0.0, 60.0, 11_000);
        let rep = catv::ChannelReport { symbol_rate: 6.9e6, ..Default::default() };
        let z = shaped(&x, 20e6, &rep, 5000.0 + best_moment(&x, 20e6, &rep, 5000.0), 300, 1.0);
        let k = qam::grid_scale(16) / rms(&z);
        let off = |v: f32| (v.abs() - 1.0).abs().min((v.abs() - 3.0).abs());
        let worst = z.iter().map(|v| off(v.re * k).max(off(v.im * k))).fold(0.0, f32::max);
        assert!(worst < 0.35, "{worst}");
    }

    #[test]
    fn noise_is_no_channel() {
        let x = noise::noise(300_000, 0.05, &mut noise::Rng(1));
        assert!(find(&Frozen::from_samples(&x, 20_000_000, 314e6)).is_empty());
    }
}
