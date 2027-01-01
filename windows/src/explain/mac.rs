//! What a Wi-Fi message says, whichever way it was sent: its fields, and in a sentence what it is for.

use super::{Field, secret};
use crate::dsp::wifi::{MacInfo, fmt_mac};

/// The field whose bytes are never shown.
const CONTENTS: &str = "Contents";

/// "everybody", or an address that the switch can hide.
fn address(a: Option<[u8; 6]>) -> String {
    match a {
        Some([255, 255, 255, 255, 255, 255]) => "everybody".into(),
        Some(a) => secret(fmt_mac(&a)),
        None => String::new(),
    }
}

/// What the message is for, in a sentence.
pub fn meaning(m: &MacInfo) -> String {
    let name = match m.ssid.as_deref() {
        None | Some("") => None,
        Some(s) => Some(format!("\"{}\"", secret(s))),
    };
    match (m.ftype, m.subtype) {
        (0, 8) => format!(
            "a network {} announces itself. Networks do this about ten times a second, unencrypted, so \
             that phones can list them.",
            name.map_or("that keeps its name to itself".into(), |n| format!("called {n}"))
        ),
        (0, 5) => format!(
            "a network {} answers a device that asked which networks there are.",
            name.map_or("without a name".into(), |n| format!("called {n}"))
        ),
        (0, 4) => match name {
            Some(n) => format!("a device asks whether the network {n} is near."),
            None => "a device asks which networks are near.".into(),
        },
        (0, _) => "a device and a network arrange something between them, such as joining or leaving.".into(),
        (1, 13) => "\"received\". Every packet for one receiver is confirmed like this; without it, the \
                    sender tries again."
            .into(),
        (1, 9) => "\"received\", for several packets at once.".into(),
        (1, 11) => "\"may I send?\". The answer keeps others silent, also those that don't hear the sender.".into(),
        (1, 12) => "\"go ahead\". Everyone else stays silent for the time it gives.".into(),
        (1, _) => "a note that keeps the traffic in order.".into(),
        (2, 4 | 12) => "it is empty. Devices send these to tell the network that they go to sleep or wake up.".into(),
        (2, _) => "somebody's data. The outside of it, like that of an envelope, can be read by all: who \
                   sends it to whom. The contents aren't for us, so the app doesn't show them."
            .into(),
        _ => "of a kind that the app doesn't know.".into(),
    }
}

/// Messages meant for everybody: beacons, and probes with their answers. The WIFI mode shows what
/// is in them; of all others only the kind and the addresses.
pub fn announces(m: &MacInfo) -> bool {
    m.ftype == 0 && matches!(m.subtype, 4 | 5 | 8) && !m.protected
}

/// How many bytes come before a message's contents.
pub fn header_len(m: &MacInfo) -> usize {
    match (m.ftype, m.subtype) {
        (1, 12 | 13) => 10,
        (1, _) => 16,
        // data: a fourth address when it is passed on between access points, and its priority
        (2, s) => 24 + if m.to_ds && m.from_ds { 6 } else { 0 } + if s >= 8 { 2 } else { 0 },
        _ => 24,
    }
}

/// The parts of a message. `b`: its bytes, with the checksum if it was read to the end; `whole`:
/// how many it has.
pub fn fields(b: &[u8], m: &MacInfo, whole: usize, fcs_ok: bool) -> Vec<Field> {
    let mut out: Vec<Field> = Vec::new();
    let partial = b.len() < whole;
    let end = if partial { b.len() } else { b.len().saturating_sub(4) };
    // `private`: could tell who somebody is; the contents are hidden always
    let mut add = |bytes: std::ops::Range<usize>, name, value: String, main, private| {
        if bytes.end <= b.len() && !bytes.is_empty() {
            let hidden = name == CONTENTS || name == "Rest";
            out.push(Field { bytes, name, value, main, hidden, private });
        }
    };
    let word = |i: usize| b.get(i..i + 2).map_or(0, |v| u16::from_le_bytes([v[0], v[1]]));
    let head = header_len(m);
    add(0..4, "Kind", m.name.into(), false, false);
    add(4..10, "To", address(m.addr1), false, true);
    if head >= 16 {
        add(10..16, "From", address(m.addr2), false, true);
    }
    if head >= 24 {
        let name = if m.ftype == 0 { "Network address" } else { "Third address" };
        add(16..22, name, address(m.addr3), false, true);
        add(22..24, "Number", (word(22) >> 4).to_string(), false, false);
        let mut at = 24;
        if m.ftype == 2 && m.to_ds && m.from_ds {
            let a = b.get(24..30).and_then(|a| a.try_into().ok());
            add(24..30, "Fourth address", address(a), false, true);
            at = 30;
        }
        if at < head {
            add(at..head, "Priority", (word(at) & 7).to_string(), false, false);
        }
    }
    if announces(m) {
        let mut i = head;
        // (a device that asks has no clock to tell)
        if m.subtype != 4 {
            let us = b.get(24..32).map_or(0, |v| u64::from_le_bytes(v.try_into().unwrap()));
            add(24..32, "Clock", running(us), false, false);
            let ms = m.interval_tu.unwrap_or(0) as f32 * 1.024;
            add(32..34, "Repeats every", format!("{ms:.0} ms"), false, false);
            let locked = word(34) & 0x10 != 0;
            add(34..36, "Abilities", if locked { "encryption required" } else { "no encryption" }.into(), false, false);
            i = 36;
        }
        while i + 2 <= end {
            let len = b[i + 1] as usize;
            let next = (i + 2 + len).min(end);
            let v = &b[i + 2..next.max(i + 2)];
            let size = || format!("{len} bytes");
            // the last: whether it could tell whose network it is
            let (name, value, main, tells) = match b[i] {
                0 => {
                    let name = match m.ssid.as_deref() {
                        None | Some("") => "(none given)".into(),
                        Some(s) => secret(s),
                    };
                    ("Name", name, true, true)
                }
                1 => ("Speeds", speeds(v), false, false),
                3 => ("Channel", v.first().map(|c| c.to_string()).unwrap_or_default(), true, false),
                5 => ("Sleepers", "devices for which something waits".into(), false, false),
                7 => ("Country", String::from_utf8_lossy(v.get(..2).unwrap_or(v)).into_owned(), false, false),
                45 => ("802.11n", "what it can do".into(), false, false),
                48 => ("Security", m.security.unwrap_or("").into(), true, false),
                50 => ("More speeds", speeds(v), false, false),
                61 => ("Channel in use", v.first().map(|c| c.to_string()).unwrap_or_default(), true, false),
                191 => ("802.11ac", "what it can do".into(), false, false),
                221 => ("Maker's own", size(), false, true),
                _ => ("Other", size(), false, true),
            };
            add(i..next, name, value, main, tells);
            i = next;
        }
        // a byte that is left over
        add(i..end, "Rest", String::new(), false, true);
    } else if m.ftype == 1 {
        // block confirmations: which packets have arrived
        add(head..end, "Details", format!("{} bytes", end.saturating_sub(head)), false, false);
    } else {
        let size = whole.saturating_sub(4 + head);
        add(head..end, CONTENTS, format!("{size} bytes, not shown"), true, true);
    }
    if !partial {
        let ok = if fcs_ok { "correct" } else { "wrong" };
        add(end..b.len(), "Checksum", ok.into(), true, false);
    }
    out
}

/// "1, 2, 5.5 Mbit/s", from the bytes that list what a network can do (in steps of 0.5; the top bit
/// marks those that every device must know).
fn speeds(v: &[u8]) -> String {
    let all: Vec<String> = v.iter().map(|s| (((s & 0x7F) as f32) / 2.0).to_string()).collect();
    format!("{} Mbit/s", all.join(", "))
}

/// How long a network has been on, from its clock.
fn running(us: u64) -> String {
    let s = us / 1_000_000;
    match (s / 86_400, s / 3600 % 24, s / 60 % 60) {
        _ if us == 0 => "0 µs (a real network counts on)".into(),
        (0, 0, m) => format!("on for {m} min {} s", s % 60),
        (0, h, m) => format!("on for {h} h {m} min"),
        (d, h, _) => format!("on for {d} days {h} h"),
    }
}
