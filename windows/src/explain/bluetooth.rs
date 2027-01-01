//! Inside Bluetooth packets: Low Energy announcements, the older "classic" kind, and the outside of
//! what belongs to a connection (Low Energy, or Logitech's own radio).
//!
//! ```text
//!  announcement:  | 10101010 | address | kind, length | contents   | checksum |   1 bit per µs
//!                 | 8 µs     | 32 µs   | 16 µs        | 8 µs/byte  | 24 µs    |
//!  classic:       | start | sync word | end | header, three times | contents |   1 bit per µs
//!                 | 4 µs  | 64 µs     | 4   | 54 µs               |          |
//! ```
//!
//! The middle of the frozen band tells which of them the BT mode was listening to.

use super::*;
use crate::freeze::Frozen;
use rfa_wireless::ble::{self, BlePacket, BleReceiver, BleTrace, parse_adv};
use rfa_wireless::btclassic::{self, ClassicPacket, ClassicReceiver, ClassicTrace, Piconet};
use rfa_wireless::example::{adv_pdu, ble_signal, piconet_signal};
use rfa_wireless::worker::{CLASSIC_RANGES, LINK_RANGES, LOGITECH_RANGES, bt_freq};
use rfa_wireless::{bleconn, logitech};

/// The rate that all of them need.
pub const RATE: u32 = 20_000_000;
/// Samples per µs.
const US: usize = 20;

/// The first page. `z`: at 4 samples per µs.
fn came(z: &[C32], what: &str, long_us: f32, signal_db: f32, noise_db: f32, threshold_db: f32) -> Page {
    arrival(z, Unit::us(4e6), what, long_us, &Arrival { signal_db, noise_db, threshold_db: Some(threshold_db) })
}

/// A made-up kitchen scale that announces itself.
pub fn example() -> Option<Story> {
    let pdu = adv_pdu([0xC2, 0x5A, 0x10, 0x20, 0x30, 0x40], "Kitchen scale");
    let mut x = ble_signal(&pdu, 38, 24_000.0, 16.0, 7);
    // (the decoder waits until the longest packet would have arrived)
    x.extend_from_slice(&x[..3000].repeat(5));
    let center = (ble::adv_freq(38) - ble::TUNE_OFFSET) as f64;
    find(&Frozen::from_samples(&x, RATE, center)).into_iter().next()
}

/// Two made-up devices with a classic connection.
pub fn classic_example() -> Option<Story> {
    let x = piconet_signal(0x3A5C71, 0x5E, 23, 24, 18.0);
    let all = find(&Frozen::from_samples(&x, RATE, bt_freq(CLASSIC_RANGES[1]) as f64));
    // one with contents
    all.into_iter().rev().find(|s| s.strip.parts.len() > 3)
}

/// Every packet in the signal that can be read.
pub fn find(f: &Frozen) -> Vec<Story> {
    if f.tuning.rate != RATE {
        return Vec::new();
    }
    let center = f.tuning.center as u64;
    let is = |list: &[u8]| list.iter().any(|&c| bt_freq(c) == center);
    if is(&CLASSIC_RANGES) {
        return classic(f);
    } else if is(&LINK_RANGES) {
        return links(f);
    } else if is(&LOGITECH_RANGES) {
        return mice(f);
    }
    let Some(ch) = [37u8, 38, 39].into_iter().find(|&c| ble::adv_freq(c) - ble::TUNE_OFFSET == center) else {
        return Vec::new();
    };
    let mut rx = BleReceiver::new(ch);
    rx.explain();
    let mut out = Vec::new();
    each_block(f, |x| rx.process(x, &mut out));
    let noise = rx.noise_db();
    out.iter().filter_map(|p| announcement(p, p.trace.as_ref()?, noise)).collect()
}

/// The signal in the pieces that the engine gets, and then silence for what is still in the works.
fn each_block(f: &Frozen, mut take: impl FnMut(&[C32])) {
    const BLOCK: u64 = 131_072;
    for at in (0..f.len()).step_by(BLOCK as usize) {
        take(&f.samples(at, at + BLOCK));
    }
    take(&vec![C32::default(); 100_000]);
}

// ------------------------------------------------------------------ announcements

/// Bits of the preamble and the address in front of the packet's header.
const SYNC: usize = 40;

fn announcement(p: &BlePacket, t: &BleTrace, noise_db: f32) -> Option<Story> {
    let long = SYNC + 8 * t.bytes.len();
    if t.bytes.len() < 5 {
        return None;
    }
    let size = t.bytes.len() - 5;
    let head = (SYNC + 16) as f32;
    let lead = BleTrace::LEAD as f32 / 4.0;
    let strip = Strip::new(
        &t.z,
        -lead,
        4.0,
        "µs",
        &[
            ("Wake-up", 0.0, 8.0),
            ("Address", 8.0, SYNC as f32),
            ("Header", SYNC as f32, head),
            ("Contents", head, head + 8.0 * size as f32),
            ("Checksum", head + 8.0 * size as f32, long as f32),
        ],
    );
    let adv = parse_adv(p);
    let khz = |v: &[f32]| v.iter().map(|v| (v / 1e3).clamp(-600.0, 600.0)).collect::<Vec<f32>>();
    let off = p.cfo_hz / 1e3;
    let mhz = ble::adv_freq(p.channel) / 1_000_000;

    let mut pages = Vec::new();
    let mut first = came(&t.z, "Bluetooth packet", long as f32, p.rssi_db, noise_db, 10.0);
    first.curious.push(format!(
        "Bluetooth devices announce themselves on three channels only: 2402, 2426 and 2480 MHz, in the gaps \
         between the usual Wi-Fi channels. This was {mhz} MHz."
    ));
    pages.push(first.source("nativewireless/rust/src/ble.rs", "BleReceiver::track_noise"));

    // ---- up and down
    let shown = (lead as usize + 24) * 4;
    pages.push(Page {
        title: "Up is 1, down is 0",
        part: Some(0),
        pictures: vec![picture(
            "Frequency, from the middle of the channel (kHz)",
            Drawn::Graph({
                let g = Graph::of(khz(&t.hz[..shown.min(t.hz.len())]), (-lead, 24.0), "µs", "kHz")
                    .range(-450.0, 450.0)
                    .level(off, "the sender's middle", SECOND);
                // the bits as they are known to be sent: 10101010 backwards, then the address
                (0..24).fold(g, |g, i| {
                    let one = (0xAAu64 | (0x8E89_BED6u64 << 8)) >> i & 1 == 1;
                    g.span(i as f32, i as f32 + 1.0, if one { "1" } else { "0" }, part_color(if i < 8 { 0 } else { 1 }))
                })
            }),
        )],
        short: "The signal is always equally strong. What changes is its frequency: a little higher for a 1, a \
                little lower for a 0, a million times a second. Every packet starts with 01010101, so that \
                receivers can get ready and find the middle between high and low."
            .into(),
        curious: vec![
            "Gaussian frequency shift keying (GFSK), about 250 kHz up and down.".into(),
            "The changes are rounded off on purpose: that keeps the signal within its 2 MHz. It also makes a \
             single 1 between zeros reach less high."
                .into(),
            format!(
                "The middle lies {off:+.1} kHz beside the channel's: the error of the sender's crystal and of the \
                 receiver's together. Bluetooth allows 150 kHz."
            ),
            source("nativewireless/rust/src/ble.rs", "BleReceiver::process"),
        ],
    });

    // ---- the address
    let at = t.matched as f32 / 4.0;
    let n = t.match_at.len() as f32 / 4.0;
    pages.push(Page {
        title: "Find the exact start",
        part: Some(1),
        pictures: vec![picture(
            "Likeness to the known start (1 = perfect), for every possible place",
            Drawn::Graph(
                Graph::of(t.match_at.clone(), (-at, n - at), "µs", "")
                    .range(-1.05, 1.15)
                    .level(0.52, "good enough to try", SECOND)
                    .level(0.0, "", GRID_LINE)
                    .mark(0.0, "here it ends"),
            ),
        )],
        short: "All Bluetooth announcements carry the same address, which every receiver knows by heart. The app \
                slides these 40 known bits along the signal. Where they fit, there is a sharp peak, and right \
                after it the packet's own bits begin."
            .into(),
        curious: vec![
            "The access address of all announcements is 8E89BED6 (hexadecimal). Two devices with a connection \
             agree on an address of their own."
                .into(),
            format!("Here the likeness is {:.2}. Noise alone passes 0.52 a few times per second.", t.match_at[t.matched]),
            "From the 40 known bits the app also measures the frequency error, before it reads the unknown ones.".into(),
            source("nativewireless/rust/src/ble.rs", "BleReceiver::search"),
        ],
    });

    // ---- certain and uncertain bits
    let show = t.soft.len().min(64);
    let top = t.soft.iter().map(|v| v.abs()).fold(1e-12, f32::max);
    let turned: Vec<usize> = t.repaired.iter().copied().filter(|&b| b < show).collect();
    let mut g = Graph::of(t.soft[..show].iter().map(|v| v / top).collect(), (SYNC as f32, (SYNC + show) as f32), "µs", "")
        .range(-1.1, 1.1)
        .bars()
        .span(SYNC as f32, head, "header", part_color(2));
    for &b in &turned {
        g = g.mark((SYNC + b) as f32 + 0.5, "corrected");
    }
    let repaired = match (p.crc_ok, p.fixed) {
        (true, 0) => "Here every bit was right at once.".to_string(),
        (true, 1) => "Here one bit was wrong. The app tried the least certain ones the other way round until the \
                      checksum fitted."
            .into(),
        (true, n) => format!(
            "Here {n} bits were wrong. The app tried the least certain ones the other way round until the checksum \
             fitted."
        ),
        _ => "Here the checksum doesn't fit, whichever uncertain bit is turned round.".into(),
    };
    pages.push(Page {
        title: "Decide each bit",
        part: Some(2),
        pictures: vec![picture("How certain each bit is: up for a 1, down for a 0", Drawn::Graph(g))],
        short: format!(
            "For every bit the app compares the signal with what a 1 and a 0 would look like, and notes how clear \
             the answer is. {repaired}"
        ),
        curious: vec![
            "It compares five bits at a time with all 32 possibilities, because a bit's shape depends on its \
             neighbours. That finds weaker signals than looking at the frequency alone."
                .into(),
            "At most two bits are corrected. With a checksum of 24 bits, a wrong packet gets through about once \
             in 800 000 tries."
                .into(),
            source("nativewireless/rust/src/ble.rs", "BitReader::bit"),
        ],
    });

    // ---- whitening
    let all = |b: &[u8]| -> Vec<bool> { b.iter().flat_map(|b| (0..8).map(move |k| b >> k & 1 == 1)).collect() };
    let few = t.air.len().min(8);
    let color = |i: usize| if i < 16 { part_color(2) } else { TEXT };
    // the random part of an address is no secret, but it is somebody's
    let hide_after = 16;
    let cells = |b: &[u8]| {
        let Drawn::Cells(mut c) = bits(&all(&b[..few]), 8, 4, color) else { unreachable!() };
        c.cells.iter_mut().skip(hide_after / 8).for_each(|c| c.0 = secret(&c.0));
        Drawn::Cells(c)
    };
    pages.push(Page {
        title: "Unmix the bits",
        part: Some(2),
        pictures: vec![
            picture("The first bytes as sent (smallest bit first)", cells(&t.air)),
            picture("Unmixed", cells(&t.bytes)),
        ],
        short: "Long rows of equal bits are hard to receive: the frequency would stay on one side. So the sender \
                turns some bits round, by a pattern that both sides know. The app turns them back."
            .into(),
        curious: vec![
            format!("The pattern (whitening) comes from a shift register, x⁷ + x⁴ + 1, that starts with the channel's number: {}.", p.channel),
            "The first two bytes are the header: what kind of packet it is and how long its contents are.".into(),
            source("nativewireless/rust/src/ble.rs", "Whitener::byte"),
        ],
    });

    // ---- message
    let fields = adv_fields(p, t.bytes.len());
    pages.push(Page {
        title: "Read the message",
        part: Some(3),
        pictures: vec![picture(
            "",
            Drawn::Message(Message { bytes: t.bytes.clone(), fields, title: format!("All {} bytes", t.bytes.len()) }),
        )],
        short: if p.crc_ok {
            format!(
                "The bits make bytes, and the bytes make a message: {} The checksum fits, so every bit is right.",
                adv_meaning(p, &adv)
            )
        } else {
            "The bits make bytes, but the checksum doesn't fit, so at least one bit is wrong. The app doesn't use \
             such a message."
                .into()
        },
        curious: vec![
            "The contents are a row of small pieces: length, kind, value. A receiver skips the kinds it doesn't know.".into(),
            "Phones change their address every 15 minutes or so, so that nobody can follow them by it.".into(),
            "Everybody in reach can read announcements; they are not encrypted. That is their purpose.".into(),
            source("nativewireless/rust/src/ble.rs", "parse_adv"),
        ],
    });
    let says = adv.name.clone().map(secret).or(adv.what.map(String::from)).or(adv.company.and_then(ble::company_name).map(String::from));
    Some(Story {
        name: kind_of(p.pdu_type()).into(),
        says: says.unwrap_or_default(),
        at: p.t as f64 / RATE as f64 - SYNC as f64 * 1e-6,
        strength_db: Some(p.rssi_db - noise_db),
        complete: p.crc_ok,
        strip,
        pages,
    })
}

const GRID_LINE: Color32 = Color32::from_gray(70);

fn kind_of(pdu: u8) -> &'static str {
    match pdu {
        0 => "Announcement, you may connect",
        1 => "Call to one device",
        2 => "Announcement",
        3 => "Question for more",
        4 => "Answer with more",
        5 => "Start of a connection",
        6 => "Announcement, ask for more",
        7 => "Pointer to a long announcement",
        _ => "Unknown kind",
    }
}

fn adv_meaning(p: &BlePacket, a: &ble::AdvInfo) -> String {
    let who = match (&a.name, a.what) {
        (Some(n), Some(w)) => format!("a device called \"{}\" ({w})", secret(n)),
        (Some(n), None) => format!("a device called \"{}\"", secret(n)),
        (None, Some(w)) => format!("a device of this kind: {w},"),
        _ => "a device that doesn't tell its name".into(),
    };
    match p.pdu_type() {
        0 => format!("{who} says that it is here and that others may connect to it."),
        1 => "a device calls another that it knows already, to connect again.".into(),
        2 => format!("{who} says that it is here. One can't connect to it."),
        3 => "a phone or computer asks a device to tell more about itself.".into(),
        4 => format!("{who} answers somebody who asked for more."),
        5 => "a phone or computer starts a connection with a device. From now on the two hop from channel to \
              channel together."
            .into(),
        6 => format!("{who} says that it is here, and tells more to those who ask."),
        7 => "a device says on which other channel its announcement follows, because it is too long for here.".into(),
        _ => "it is of a kind that the app doesn't know.".into(),
    }
}

/// The parts of an announcement. Everything in the packet belongs to one of them.
fn adv_fields(p: &BlePacket, len: usize) -> Vec<Field> {
    let b = &p.payload;
    let mut out: Vec<Field> = Vec::new();
    // `at` counts from the start of the packet's bytes, two before the contents
    let mut add = |from: usize, to: usize, name, value: String, main, private| {
        if from < to && to <= len {
            out.push(Field { bytes: from..to, name, value, main, hidden: false, private });
        }
    };
    let kind = format!("{} ({})", kind_of(p.pdu_type()), ble::pdu_name(p.pdu_type()));
    add(0, 1, "Kind", kind, false, false);
    add(1, 2, "Length", format!("{} bytes", b.len()), false, false);
    let end = 2 + b.len();
    let address = |at: usize| -> String {
        let a: Option<[u8; 6]> = b.get(at..at + 6).map(|s| [s[5], s[4], s[3], s[2], s[1], s[0]]);
        a.map(|a| secret(ble::fmt_addr(&a))).unwrap_or_default()
    };
    let mut i = 2;
    match p.pdu_type() {
        0 | 2 | 4 | 6 if b.len() >= 6 => {
            add(2, 8, "From", address(0), false, true);
            i = 8;
            while i + 1 < end {
                let n = b[i - 2] as usize;
                if n == 0 || i + 1 + n > end {
                    break;
                }
                let v = &b[i..i - 1 + n];
                let (name, value, main, tells) = piece(b[i - 1], v);
                add(i, i + 1 + n, name, value, main, tells);
                i += 1 + n;
            }
        }
        1 | 3 | 5 if b.len() >= 12 => {
            add(2, 8, "From", address(0), false, true);
            add(8, 14, "To", address(6), false, true);
            i = 14;
            if p.pdu_type() == 5 {
                add(14, end, "Agreement", "address, timing and channels of the connection".into(), false, true);
                i = end;
            }
        }
        7 => {
            let a = parse_adv(p);
            let to = a.aux.map_or("details of the long one".into(), |x| format!("goes on on channel {} ({})", x.channel, x.phy));
            add(2, end, "Pointer", to, true, true);
            i = end;
        }
        _ => {}
    }
    add(i, end, "Rest", "not in pieces the app knows".into(), false, true);
    add(end, end + 3, "Checksum", if p.crc_ok { "correct" } else { "wrong" }.into(), true, false);
    out
}

/// One piece of an announcement: name, value, important?, could tell who somebody is?
fn piece(kind: u8, v: &[u8]) -> (&'static str, String, bool, bool) {
    let services = || {
        let all = v.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
        all.map(|u| ble::service_name(u).map_or(format!("{u:04X}"), |n| n.into())).collect::<Vec<String>>().join(", ")
    };
    match kind {
        0x01 => {
            let f = v.first().copied().unwrap_or(0);
            let seen = if f & 3 != 0 { "can be found" } else { "doesn't want to be found" };
            let classic = if f & 4 != 0 { "only Low Energy" } else { "also classic Bluetooth" };
            ("Abilities", format!("{seen}, {classic}"), false, false)
        }
        0x02 | 0x03 => ("Services", services(), false, false),
        0x06 | 0x07 => ("Services", "a maker's own".into(), false, false),
        0x08 | 0x09 => {
            let name = String::from_utf8_lossy(v).trim_end_matches('\0').to_string();
            (if kind == 9 { "Name" } else { "Short name" }, secret(name), true, true)
        }
        0x0A => ("Sent with", format!("{} dBm", v.first().map_or(0, |&b| b as i8)), false, false),
        0x16 => ("Service data", services_first(v), false, true),
        0x19 => ("Looks like", format!("category {}", v.first().map_or(0, |b| *b as u16) + 256 * v.get(1).map_or(0, |b| *b as u16)), false, false),
        0xFF => {
            let id = v.get(..2).map(|c| u16::from_le_bytes([c[0], c[1]]));
            let who = id.and_then(ble::company_name).unwrap_or("unknown company");
            ("Maker's own", format!("{who}, {} bytes", v.len().saturating_sub(2)), true, true)
        }
        _ => ("Other", format!("kind {kind:02X}, {} bytes", v.len()), false, true),
    }
}

fn services_first(v: &[u8]) -> String {
    let id = v.get(..2).map(|c| u16::from_le_bytes([c[0], c[1]]));
    let who = id.map(|u| ble::service_name(u).map_or(format!("{u:04X}"), |n| n.into())).unwrap_or_default();
    format!("{who}, {} bytes", v.len().saturating_sub(2))
}

// ------------------------------------------------------------------ classic

fn classic(f: &Frozen) -> Vec<Story> {
    let mut rx = ClassicReceiver::new();
    rx.explain();
    let mut all = Vec::new();
    each_block(f, |x| rx.process(x, &mut all));
    all.sort_by(|a, b| a.t_us.total_cmp(&b.t_us));
    // what the header says shows only once the piconet's clock is known, so go through them twice
    let mut nets: std::collections::HashMap<u32, Piconet> = Default::default();
    let mut kinds = vec![None; all.len()];
    for _ in 0..2 {
        for (p, k) in all.iter().zip(&mut kinds) {
            let found = nets.entry(p.lap).or_insert_with(Piconet::new).add(p);
            *k = found.or(*k);
        }
        // (their times count from the first packet again)
        let known: Vec<(u32, Option<u8>)> = nets.iter().map(|(l, n)| (*l, n.uap())).collect();
        if known.iter().all(|n| n.1.is_some()) {
            break;
        }
    }
    let center = (f.tuning.center / 1e6).round() as i32;
    let hops = |lap: u32| -> Vec<(f32, f32)> {
        all.iter().filter(|p| p.lap == lap).map(|p| (p.t_us as f32 / 1e3, (center + ClassicReceiver::offset_mhz(p.channel)) as f32)).collect()
    };
    let x_noise = noise_1mhz(f);
    all.iter()
        .zip(kinds)
        .filter_map(|(p, kind)| {
            let t = p.trace.as_ref()?;
            let at = p.t_us - 4.0;
            let long = p.dur_us.min(500.0) + 20.0;
            let from = ((at - 10.0).max(0.0) * US as f64) as u64;
            let x = f.samples(from, from + (long as f64 * US as f64) as u64);
            let mhz = center + ClassicReceiver::offset_mhz(p.channel);
            let z = baseband(&x, RATE as f64, ClassicReceiver::offset_mhz(p.channel) as f64 * 1e6, 0.6e6, 5);
            let start = ((at * US as f64) as u64 - from) as f32 / US as f32;
            Some(classic_story(p, t, kind, nets[&p.lap].uap(), &z, start, mhz, &hops(p.lap), x_noise))
        })
        .collect()
}

/// The noise in 1 MHz, dBFS: a low percentile of the power, beside what is sent.
fn noise_1mhz(f: &Frozen) -> f32 {
    let x = f.samples(0, 2_000_000.min(f.len()));
    let mut p: Vec<f32> = x.chunks(200).map(power).collect();
    let k = p.len() / 5;
    if p.is_empty() {
        return -60.0;
    }
    db(*p.select_nth_unstable_by(k, f32::total_cmp).1 / 20.0)
}

#[allow(clippy::too_many_arguments)]
fn classic_story(
    p: &ClassicPacket,
    t: &ClassicTrace,
    kind: Option<u8>,
    uap: Option<u8>,
    z: &[C32],
    start: f32,
    mhz: i32,
    hops: &[(f32, f32)],
    noise_db: f32,
) -> Story {
    let shown = z.len() as f32 / 4.0 - start;
    let mut parts = vec![("Wake-up", 0.0, 4.0), ("Sync word", 4.0, 68.0)];
    if p.header.is_some() {
        parts.push(("Header", 72.0, 126.0));
        if p.dur_us > btclassic::BARE_US {
            parts.push(("Contents", 126.0, p.dur_us.min(shown)));
        }
    }
    let mut strip = Strip::new(z, -start, 4.0, "µs", &parts);
    strip.until = (p.dur_us > shown).then_some(p.dur_us);
    let mut pages = vec![
        came(z, "Bluetooth packet", p.dur_us, p.rssi_db, noise_db, 10.0)
            .source("nativewireless/rust/src/btclassic.rs", "ClassicReceiver::scan_channel"),
    ];

    // ---- hopping: when and where the packets of this connection were
    let (t0, t1) = (hops[0].0, hops[hops.len() - 1].0.max(hops[0].0 + 1.0));
    // a waterfall of 1 MHz columns and time rows
    let (rows, first) = (40usize, mhz - (mhz - 2402).rem_euclid(20));
    let low = first.min(hops.iter().map(|h| h.1 as i32).min().unwrap_or(first));
    let mut values = vec![0.05f32; rows * 20];
    for &(at, m) in hops {
        let y = (((at - t0) / (t1 - t0)) * (rows - 1) as f32) as usize;
        let x = (m as i32 - low).clamp(0, 19) as usize;
        values[y * 20 + x] = if at == p.t_us as f32 / 1e3 { 1.0 } else { 0.55 };
    }
    pages.push(Page {
        title: "Always somewhere else",
        part: None,
        pictures: vec![picture(
            "The packets of this connection: time downwards, frequency across. The brightest is this one.",
            Drawn::Image(Image {
                width: 20,
                values,
                x: (low as f32, low as f32 + 20.0),
                x_unit: "MHz",
                y: (0.0, t1 - t0),
                y_unit: "ms",
                marks: Vec::new(),
            }),
        )],
        short: format!(
            "Two devices with a connection never stay on one channel. After every packet they jump to another of 79 \
             channels, 1600 times a second at most, in an order that only the two of them know. If one channel is \
             disturbed, only that packet is lost. This one came on {mhz} MHz."
        ),
        curious: vec![
            "Frequency hopping spread spectrum. A time slot lasts 0.625 ms; packets take 1, 3 or 5 slots.".into(),
            format!(
                "The app listens to 20 of the 79 channels at once and heard {} packets of this connection in the \
                 frozen signal. The others came on channels outside of what it can hear.",
                hops.len()
            ),
            source("nativewireless/rust/src/btclassic.rs", "ClassicReceiver::filter_bank"),
        ],
    });

    // ---- the sync word
    let word = &t.turns[..64.min(t.turns.len())];
    let deg = |v: &f32| v.to_degrees();
    let ones: Vec<bool> = word.iter().map(|&v| v > t.middle).collect();
    let mut graph = Graph::of(word.iter().map(deg).collect(), (4.0, 68.0), "µs", "°").range(-130.0, 130.0);
    graph = graph.level(t.middle.to_degrees(), "the middle: above it is a 1", SECOND);
    pages.push(Page {
        title: "Who is it for?",
        part: Some(1),
        pictures: vec![
            picture("How far the arrow turns during each bit (degrees)", Drawn::Graph(graph)),
            picture(
                "The 64 bits; coloured: the address",
                {
                    let Drawn::Cells(mut c) = bits(&ones, 8, 4, |i| if (32..64).contains(&i) { part_color(1) } else { TEXT })
                    else { unreachable!() };
                    c.cells.iter_mut().for_each(|c| c.0 = secret(&c.0));
                    Drawn::Cells(c)
                },
            ),
        ],
        short: format!(
            "Every connection has a sync word of its own. The two devices wait for it and ignore everything else. It \
             is made from three bytes of the address of the device that leads: {}.",
            secret(format!("{:06X}", p.lap))
        ),
        curious: vec![
            "24 bits of address make 64 bits, by a code whose words differ in at least 14 places. So a word with a \
             few wrong bits can still be told from all others."
                .into(),
            format!("Here {} of the 64 bits were wrong.", t.errors),
            format!(
                "The middle lies {:+.0} kHz beside the channel's: the frequency error of the two radios.",
                t.middle / std::f32::consts::TAU * 1e3
            ),
            source("nativewireless/rust/src/btclassic.rs", "lap_of"),
        ],
    });

    // ---- the header
    if let Some(h) = p.header {
        let votes: Vec<(String, Color32)> = (0..18)
            .flat_map(|b| (0..3).map(move |r| (b, r)))
            .map(|(b, r)| {
                let one = t.turns.get(68 + 3 * b + r).is_some_and(|&v| v > t.middle);
                // one that was outvoted
                let odd = one != (h >> b & 1 == 1);
                (if one { "1" } else { "0" }.to_string(), if odd { BAD } else { part_color(b) })
            })
            .collect();
        let lost = votes.iter().filter(|v| v.1 == BAD).count();
        let mut rows = vec![row("", "as sent (mixed)", (0..18).map(|b| if h >> b & 1 == 1 { '1' } else { '0' }).collect::<String>())];
        rows.push(row(
            "",
            "kind",
            kind.map_or("not known: the connection's clock isn't clear yet".into(), |k| btclassic::type_name(k).to_string()),
        ));
        rows.push(row(
            "",
            "leader's address",
            match uap {
                Some(u) => secret(format!("..{u:02X}{:06X}", p.lap)),
                None => secret(format!("..??{:06X}", p.lap)),
            },
        ));
        rows.push(row("", "length", format!("{:.0} millionths of a second", p.dur_us)));
        pages.push(Page {
            title: "Three votes per bit",
            part: Some(2),
            pictures: vec![
                picture("The header: 18 bits, each sent three times", Drawn::Cells(Cells { cells: votes, per_row: 9 })),
                picture("What can be told from it", Drawn::Rows(rows)),
            ],
            short: format!(
                "The header matters so much that every bit of it is sent three times, and the majority counts. Here \
                 {}. The bits are also mixed by a pattern that depends on the connection's clock. By trying all 64 \
                 possibilities on several packets the app finds the one that always makes sense.",
                match lost {
                    0 => "all votes agreed".to_string(),
                    1 => "one vote was wrong and didn't count".into(),
                    n => format!("{n} votes were wrong and didn't count"),
                }
            ),
            curious: vec![
                "Forward error correction with rate 1/3. The header has a checksum of 8 bits.".into(),
                "That checksum starts from one more byte of the leader's address, so the byte can be worked out from \
                 it."
                    .into(),
                if p.dur_us > btclassic::BARE_US {
                    "What follows are the contents. They belong to the two devices and are nearly always encrypted. \
                     The app doesn't read them, so it stops here."
                        .into()
                } else {
                    "This packet ends here: it has no contents. Such packets only keep the connection going.".to_string()
                },
                source("nativewireless/rust/src/btclassic.rs", "uap_of"),
            ],
        });
    }
    Story {
        name: kind.map_or("Classic packet".into(), |k| format!("Classic: {}", btclassic::type_name(k))),
        says: secret(format!("{:06X}", p.lap)) + &format!(" on {mhz} MHz"),
        at: (p.t_us - 4.0) / 1e6,
        strength_db: Some(p.rssi_db - noise_db),
        complete: p.header.is_some() && t.errors == 0,
        strip,
        pages,
    }
}

// ------------------------------------------------------------------ the outside of connections

/// What can be told from outside of a packet that belongs to a connection.
struct Outside {
    /// start and length, µs
    at_us: f64,
    long_us: f32,
    mhz: f64,
    /// bits per µs
    speed: u8,
    strength_db: f32,
    noise_db: f32,
    /// half the distance between the frequencies for 1 and 0, kHz
    deviation: f32,
    /// parts and the first bits' meaning
    preamble_us: f32,
    head_us: f32,
    tail_us: f32,
    name: String,
    says: String,
    rows: Vec<Row>,
    checked: bool,
    short: String,
    curious: Vec<String>,
    /// the file with its decoder
    code: &'static str,
}

fn outside(f: &Frozen, o: Outside) -> Story {
    let from = ((o.at_us - 12.0).max(0.0) * US as f64) as u64;
    let x = f.samples(from, from + ((o.long_us as f64 + 24.0) * US as f64) as u64);
    let offset = o.mhz * 1e6 - f.tuning.center;
    let z = baseband(&x, RATE as f64, offset, 0.65e6 * o.speed as f64, 5);
    let start = (o.at_us - from as f64 / US as f64) as f32;
    let contents = o.long_us - o.tail_us;
    let strip = Strip::new(
        &z,
        -start,
        4.0,
        "µs",
        &[
            ("Wake-up", 0.0, o.preamble_us),
            ("Address, header", o.preamble_us, o.head_us),
            ("Contents", o.head_us, contents.max(o.head_us)),
            ("Checksum", contents.max(o.head_us), o.long_us),
        ],
    );
    let hz = frequency(&z, 4e6, 2);
    // the first bytes: the wake-up and a little of the address
    let n = (((start + o.preamble_us + 8.0) * 4.0) as usize).min(hz.len());
    let khz: Vec<f32> = hz[..n].iter().map(|v| (v / 1e3).clamp(-900.0, 900.0)).collect();
    let pages = vec![
        came(&z, "packet of a connection", o.long_us, o.strength_db, o.noise_db, 7.0).source(o.code, "Receiver::scan_channel"),
        Page {
            title: "Up is 1, down is 0",
            part: Some(0),
            pictures: vec![picture(
                "Frequency at the start (kHz from the middle of the channel)",
                Drawn::Graph(
                    Graph::of(khz, (-start, n as f32 / 4.0 - start), "µs", "kHz")
                        .range(-2.6 * o.deviation, 2.6 * o.deviation)
                        .span(0.0, o.preamble_us, "wake-up", part_color(0))
                        .level(0.0, "", GRID_LINE),
                ),
            )],
            short: format!(
                "The frequency goes up for a 1 and down for a 0, {} million times a second. The first bits just go up \
                 and down in turn, so that the receiver can get ready.",
                o.speed
            ),
            curious: vec![format!("Frequency shift keying, about {:.0} kHz up and down.", o.deviation), source(o.code, "Receiver::burst")],
        },
        Page {
            title: "The outside of the envelope",
            part: Some(1),
            pictures: vec![picture("What can be told", Drawn::Rows(o.rows))],
            short: o.short,
            curious: o.curious,
        }
        .source(o.code, "Receiver::decode"),
    ];
    Story {
        name: o.name,
        says: o.says,
        at: o.at_us / 1e6,
        strength_db: Some(o.strength_db - o.noise_db),
        complete: o.checked,
        strip,
        pages,
    }
}

fn links(f: &Frozen) -> Vec<Story> {
    let mut rx = bleconn::Receiver::new((f.tuning.center / 1e6) as u16);
    let mut all = Vec::new();
    each_block(f, |x| rx.process(x, &mut all));
    let noise = rx.noise_db();
    let story = |p: &bleconn::Packet| {
        let speed = if p.fast { 2 } else { 1 };
        let k = speed as f32;
        let preamble = 8.0;
        outside(
            f,
            Outside {
                at_us: p.t_us,
                long_us: p.dur_us,
                mhz: p.mhz as f64,
                speed,
                strength_db: p.rssi_db,
                noise_db: noise,
                deviation: 250.0 * k,
                preamble_us: preamble,
                head_us: preamble + 48.0 / k,
                tail_us: 24.0 / k,
                name: if p.bytes == 0 { "Connection, empty packet" } else { "Connection, with contents" }.into(),
                says: secret(format!("{:08X}", p.addr)) + &format!(" on {} MHz", p.mhz),
                rows: vec![
                    row("", "connection", secret(format!("{:08X}", p.addr))),
                    row("", "kind", if p.llid == 3 { "control" } else { "data" }),
                    row("", "channel", format!("{} MHz", p.mhz)),
                    row("", "contents", if p.bytes == 0 { "none".into() } else { format!("{} bytes, not shown", p.bytes) }),
                    row("", "checksum", if p.crc_ok { "correct" } else { "wrong" }),
                ],
                checked: p.crc_ok,
                short: format!(
                    "This packet belongs to a connection between two devices. Like the outside of an envelope, anybody \
                     can read which connection it is and how long the contents are. {}",
                    if p.bytes == 0 {
                        "This one is empty: it only keeps the connection going."
                    } else {
                        "The contents are for the two of them, so the app doesn't show them."
                    }
                ),
                curious: vec![
                    "The connection's address was agreed on at its start, and is random. It doesn't tell who the devices \
                     are."
                        .into(),
                    "The checksum's start value is a secret of the connection too. The app works it out by running the \
                     checksum backwards; when two packets give the same value, the connection is real."
                        .into(),
                    "Contents are encrypted in nearly all connections.".into(),
                ],
                code: "nativewireless/rust/src/bleconn.rs",
            },
        )
    };
    all.iter().map(story).collect()
}

fn mice(f: &Frozen) -> Vec<Story> {
    let mut rx = logitech::Receiver::new();
    let mut all = Vec::new();
    each_block(f, |x| rx.process(x, &mut all));
    let noise = rx.noise_db();
    let story = |p: &logitech::Packet| {
        let mhz = f.tuning.center / 1e6 + logitech::Receiver::offset_hz(p.channel) as f64 / 1e6;
        let kind = p.frame.map_or(if p.bytes == 0 { "ACK" } else { "Other" }, logitech::frame_name);
        let from = if p.frame.is_some_and(logitech::from_device) { "the mouse or keyboard" } else { "the receiver, or not known" };
        outside(
            f,
            Outside {
                at_us: p.t_us,
                // preamble, address, control field and checksum: 73 bits at 2 Mbit/s
                long_us: 36.5 + 4.0 * p.bytes as f32,
                mhz,
                speed: 2,
                strength_db: p.rssi_db,
                noise_db: noise,
                deviation: 320.0,
                preamble_us: 4.0,
                head_us: 28.5,
                tail_us: 8.0,
                name: format!("Logitech: {kind}"),
                says: format!("on {mhz:.0} MHz"),
                rows: vec![
                    row("", "device", secret(logitech::fmt_addr(&p.addr))),
                    row("", "from", from),
                    row("", "kind", kind),
                    row("", "channel", format!("{mhz:.0} MHz")),
                    row("", "contents", if p.bytes == 0 { "none".into() } else { format!("{} bytes, not shown", p.bytes) }),
                    row("", "checksum", "correct"),
                ],
                checked: true,
                short: "This is a wireless mouse or keyboard with Logitech's own radio. The app reads which device it \
                        is and what kind of report it sends. What was typed or moved is not shown."
                    .into(),
                curious: vec![
                    "\"Enhanced ShockBurst\", from the chips of Nordic Semiconductor: 2 Mbit/s, on one of 24 channels."
                        .into(),
                    "The app drops the contents as soon as the checksum has been verified. Most keyboards encrypt \
                     theirs anyway."
                        .into(),
                ],
                code: "nativewireless/rust/src/logitech.rs",
            },
        )
    };
    all.iter().map(story).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcement_example() {
        let s = example().unwrap();
        s.check();
        assert!(s.complete);
        assert_eq!(s.pages.len(), 6);
        let all = s.texts(false);
        assert!(all.contains("Kitchen scale") && all.contains("Espressif"), "{all}");
        assert!(all.contains("From: C2:5A:10:20:30:40"), "{all}");
        let hidden = s.texts(true);
        assert!(!hidden.contains("Kitchen") && !hidden.contains("5A:10") && !hidden.contains("C25A"), "{hidden}");
    }

    #[test]
    fn classic_connection_example() {
        let s = classic_example().unwrap();
        s.check();
        assert_eq!(s.pages.len(), 4);
        // its kind was worked out, and so was one more byte of the address
        assert!(s.name.contains("DH"), "{}", s.name);
        let all = s.texts(false);
        assert!(all.contains("..5E3A5C71"), "{all}");
        assert!(!s.texts(true).contains("3A5C71"));
    }

    /// Every packet of a piconet is found, in the order of time.
    #[test]
    fn whole_piconet() {
        let x = piconet_signal(0x3A5C71, 0x5E, 23, 12, 18.0);
        let all = find(&Frozen::from_samples(&x, RATE, bt_freq(CLASSIC_RANGES[1]) as f64));
        assert_eq!(all.len(), 12);
        assert!(all.is_sorted_by(|a, b| a.at < b.at));
        all.iter().for_each(|s| s.check());
        // nothing is there to find at a frequency that isn't one of the BT mode's
        assert!(find(&Frozen::from_samples(&x, RATE, 2.45e9)).is_empty());
    }

    fn quiet(n: usize) -> Vec<C32> {
        let mut seed = 7u32;
        let mut r = move || {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            ((seed >> 16) & 0xFF) as f32 / 255.0 - 0.5
        };
        (0..n).map(|_| C32::new(r(), r()) * 0.01).collect()
    }

    /// Of connections only the outside shows.
    #[test]
    fn connections_stay_closed() {
        use rfa_wireless::example::link_packet;
        let center = (bt_freq(LINK_RANGES[1]) / 1_000_000) as u16;
        let mut x = quiet(400_000);
        let secret_text = b"a secret";
        let mut pdu = vec![2, 8];
        pdu.extend(secret_text);
        for (i, mhz) in [center - 3, center + 1, center + 3, center - 1].into_iter().enumerate() {
            link_packet(&mut x, 40_000 + i * 80_000, center, mhz, 0.0, false, (0x5065_52A6, 0x12_3456), &pdu);
        }
        let all = find(&Frozen::from_samples(&x, RATE, center as f64 * 1e6));
        // (the first is needed to know the connection)
        assert_eq!(all.len(), 3);
        for s in &all {
            s.check();
            let text = s.texts(false);
            assert!(text.contains("506552A6") && text.contains("8 bytes, not shown"), "{text}");
            assert!(!text.contains("61207365"), "{text}");
            assert!(!s.texts(true).contains("506552A6"));
        }
    }

    #[test]
    fn mice_stay_closed() {
        use rfa_wireless::example::mouse_packet;
        let mut x = quiet(200_000);
        // a mouse report with its checksum
        let mut report = vec![0u8, 0xC2, 0, 0, 5, 0xF0, 0xFF, 0, 0];
        report.push(report.iter().fold(0u8, |a, &b| a.wrapping_sub(b)));
        for i in 0..3 {
            mouse_packet(&mut x, 30_000 + 50_000 * i, 2, 0.0, ([0x12, 0x34, 0x56, 0x78, 7], i as u8, &report));
        }
        let all = find(&Frozen::from_samples(&x, RATE, bt_freq(LOGITECH_RANGES[0]) as f64));
        assert_eq!(all.len(), 3);
        let text = all[0].texts(false);
        all[0].check();
        assert!(text.contains("Logitech: Mouse") && text.contains("10 bytes, not shown"), "{text}");
        assert!(!all[0].texts(true).contains("12:34"));
    }
}
