//! The remotes that use plain pulse width coding, as a table.
//!
//! Each entry has the timing ([`Pwm`]) and a function that checks the bits and names what is in
//! them. What the pulses look like and what the bits mean was learnt from the Sub-GHz library of
//! the Flipper Zero *Unleashed* firmware (GPL-3.0, <https://github.com/DarkFlippers/unleashed-firmware>)
//! by many contributors; the code here is new. "Philips fan" isn't in there: it was worked out from
//! recordings of one remote. The formats that don't fit are in [`super::special`].
//!
//! **Rolling codes.** Many gate and garage remotes send a new number at every press, encrypted with
//! a key of the manufacturer. This program has no such keys: it shows what is sent openly (often
//! the serial number and the button) and says that the rest is encrypted. It can't transmit either.

use super::pulse::Last::{Bit, Stop, StopThenNext};
use super::pulse::Order::{OffOn, OnOff};
use super::pulse::{LONG, OFF, ON, Pwm, reverse};

/// What a frame says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    /// another name for the same coding, when the contents tell
    pub name: Option<&'static str>,
    /// number of this remote
    pub serial: Option<u64>,
    pub button: String,
    /// counts the presses (rolling codes)
    pub counter: Option<u32>,
    /// everything else, such as the position of switches
    pub note: String,
    /// the code without the parts that differ between the repeats of one press
    pub same: Option<u128>,
    /// a checksum or fixed pattern was right, so one frame is enough to believe it
    pub sure: bool,
}

impl Info {
    /// Believed, and not just a list of pulse lengths (those of unknown signals have no other parts).
    pub fn sure_code(&self) -> bool {
        self.sure && (self.serial.is_some() || !self.button.is_empty())
    }
}

pub struct Protocol {
    pub name: &'static str,
    /// what it is mostly found in
    pub used: &'static str,
    /// sends a new code at every press
    pub rolling: bool,
    pub pwm: Pwm,
    /// None: this can't be right
    pub read: fn(u128, usize) -> Option<Info>,
}

fn hex(x: u128) -> String {
    format!("{x:X}")
}

/// Serial number and button.
fn id(serial: u128, button: impl Into<String>) -> Info {
    Info { serial: Some(serial as u64), button: button.into(), ..Default::default() }
}
fn note(s: String) -> Option<Info> {
    Some(Info { note: s, ..Default::default() })
}
/// Not only a serial number but also a check that was right.
fn sure(i: Info) -> Option<Info> {
    Some(Info { sure: true, ..i })
}

/// Coding switches with two positions, first bit first.
fn switches(x: u128, n: usize) -> String {
    let s: String = (0..n).rev().map(|k| if x >> k & 1 == 1 { '1' } else { '0' }).collect();
    format!("switches {s}")
}
/// The same, for switches that aren't sent in the order in which they sit in the remote.
fn mixed_switches(x: u128, places: &[usize]) -> String {
    switches(places.iter().fold(0, |s, k| s << 1 | x >> k & 1), places.len())
}
/// Coding switches with three positions (+ 0 −), two bits each.
fn tristate(x: u128, n: usize, plus: u128, zero: u128, minus: u128) -> String {
    let one = |v: u128| match v {
        v if v == plus => '+',
        v if v == zero => '0',
        v if v == minus => '−',
        _ => '?',
    };
    format!("switches {}", (0..n).rev().map(|k| one(x >> (2 * k) & 3)).collect::<String>())
}

/// CRC with 8 bits, highest bit first.
pub fn crc8(bytes: &[u8], poly: u8, start: u8) -> u8 {
    bytes.iter().fold(start, |crc, b| (0..8).fold(crc ^ b, |c, _| if c & 0x80 != 0 { c << 1 ^ poly } else { c << 1 }))
}

/// A list entry of `names`, or the number.
pub fn named(k: u128, names: &[&str]) -> String {
    names.get(k as usize).filter(|n| !n.is_empty()).map_or_else(|| hex(k), |n| n.to_string())
}

// ---------- the contents, one function per format

fn constant(_: u128, _: usize) -> Option<Info> {
    Some(Info::default())
}

fn came(_: u128, n: usize) -> Option<Info> {
    let name = match n {
        18 => Some("Airforce"),
        25 => Some("Prastel"),
        _ => None,
    };
    Some(Info { name, ..Default::default() })
}

fn gate_tx(d: u128, n: usize) -> Option<Info> {
    let r = reverse(d, n);
    Some(id((r & 0xFF) << 12 | (r >> 8 & 0xFF) << 4 | r >> 20 & 15, hex(r >> 16 & 15)))
}

/// One byte step of the generator that hides the counter of Ditec and Prastel.
fn step(x: u8, times: u8) -> u8 {
    (0..times).fold(x, |x, _| x.wrapping_mul(21).wrapping_add(1))
}

/// Ditec and Prastel mix their bits in the same way, without a key. Returns 7 plain bytes.
fn unmix(d: u128, n: usize) -> [u8; 7] {
    // Prastel leaves out 12 bits that are always the same
    let d = if n == 42 { (d >> 30 & 0xFFF) << 32 | (d << 2 & 0xFFFF_FFFF) } else { d << 2 };
    let all = d & 0xFF_FFFF_FFFF;
    // the last five bytes are turned by three places
    let turned = all >> 3;
    let mut b = [0u8; 7];
    (b[0], b[1]) = ((d >> 48) as u8, (d >> 40) as u8);
    for (k, x) in b[2..].iter_mut().enumerate() {
        *x = (turned >> (32 - 8 * k)) as u8;
    }
    b[2] = !(b[2] & 0xDF).rotate_left(4);
    b = b.map(u8::reverse_bits);
    b[5] ^= b[6] >> 7;
    b[5] = step(b[5], 2);
    b[6] = step(b[6], 0u8.wrapping_sub(b[5]));
    b[5] ^= 0xA7;
    b[6] ^= 0x69;
    b
}

fn ditec(d: u128, n: usize) -> Option<Info> {
    let b = unmix(d, n);
    let button = if b[2] & 15 == 0 { "Program".into() } else { hex(b[2] as u128 & 15) };
    let serial = u32::from_be_bytes([b[0], b[4], b[1], b[3]]);
    Some(Info { counter: Some(b[5] as u32 | (b[6] as u32) << 8), ..id(serial as u128, button) })
}

fn prastel(d: u128, n: usize) -> Option<Info> {
    let b = unmix(d, n).map(|x| x as u128);
    let serial = (b[1] & 0xF0) << 8 | b[3] | (b[4] << 12 & 0xF0000) | (b[2] & 15) << 8 | (b[2] & 0x80) << 13;
    let button = match b[4] & 15 {
        14 => "1",
        13 => "2",
        11 => "3",
        7 => "4",
        _ => "?",
    };
    Some(Info { counter: Some((b[5] | b[6] << 8) as u32), ..id(serial, button) })
}

fn ansonic(d: u128, _: usize) -> Option<Info> {
    Some(Info { button: hex(d >> 1 & 3), note: mixed_switches(d, &[11, 10, 9, 8, 7, 6, 5, 4, 0, 3]), ..Default::default() })
}

fn aok(d: u128, _: usize) -> Option<Info> {
    let sum = (1..7).fold(0u8, |s, k| s.wrapping_add((d >> (8 * k)) as u8));
    if d >> 56 != 0xA3 || sum != d as u8 {
        return None;
    }
    let button = match d >> 8 & 0x7F {
        0x0B => "Up".into(),
        0x23 => "Stop".into(),
        0x24 => "Released".into(),
        0x43 => "Down".into(),
        0x53 => "Program".into(),
        b => hex(b),
    };
    let ch = ((d >> 16) as u16).swap_bytes();
    let list: Vec<_> = (0..16).filter(|k| ch >> k & 1 == 1).map(|k| (k + 1).to_string()).collect();
    sure(Info { note: format!("channel {}", list.join(", ")), ..id(d >> 32 & 0xFFFFFF, button) })
}

fn bett(d: u128, _: usize) -> Option<Info> {
    note(tristate(d, 9, 3, 2, 0))
}

fn clemsa(d: u128, _: usize) -> Option<Info> {
    Some(Info { button: hex(d & 3), note: tristate(d >> 2, 8, 3, 2, 0), ..Default::default() })
}

fn doitrand(d: u128, _: usize) -> Option<Info> {
    Some(Info { button: hex(d >> 18 & 3), note: mixed_switches(d, &[15, 32, 31, 30, 29, 36, 35, 34, 33, 25]), ..Default::default() })
}

fn dooya(d: u128, _: usize) -> Option<Info> {
    let button = match d & 0xFF {
        0x11 => "Up (long)".into(),
        0x1E => "Up".into(),
        0x33 => "Down (long)".into(),
        0x3C => "Down".into(),
        0x55 => "Stop".into(),
        0x79 => "Up + Down".into(),
        0x80 => "Up + Stop".into(),
        0x81 => "Down + Stop".into(),
        0xCC => "P2".into(),
        b => hex(b),
    };
    let ch = if d >> 12 & 15 == 0 { "single channel".into() } else { format!("channel {}", d >> 8 & 15) };
    Some(Info { note: ch, ..id(d >> 16, button) })
}

/// The first part is sent openly, the second is encrypted.
fn faac_slh(d: u128, _: usize) -> Option<Info> {
    if d >> 48 == 0x520F && d & 0xFF == 0 {
        return Some(Info { note: "master remote in programming mode".into(), ..Default::default() });
    }
    Some(id(d >> 36, hex(d >> 32 & 15)))
}

fn faac_tm(d: u128, _: usize) -> Option<Info> {
    note(switches(d, 12))
}

fn feron(d: u128, _: usize) -> Option<Info> {
    if (d >> 8 & 0xFF) ^ 0xFF != d & 0xFF {
        return None;
    }
    sure(id(d >> 16, format!("command {:02X}", d >> 8 & 0xFF)))
}

fn four_bit_button(d: u128, _: usize) -> Option<Info> {
    Some(id(d >> 4, hex(d & 15)))
}

fn gangqi(d: u128, _: usize) -> Option<Info> {
    const B: [&str; 16] = [
        "", "Leave settings", "Volume", "", "Vibration sensitivity", "Settings", "Ringtone", "Ring", "", "", "", "Alarm", "", "Arm", "Disarm", "",
    ];
    Some(id(d >> 16 & 0xFFFFF, named(d >> 10 & 15, &B)))
}

fn hay21(d: u128, _: usize) -> Option<Info> {
    let button = match d >> 13 & 0xFF {
        0x5A => "On/Off".into(),
        0xC3 => "Mode".into(),
        0x88 => "Hold".into(),
        b => hex(b),
    };
    Some(Info { counter: Some((d >> 1 & 15) as u32), ..id(d >> 5 & 0xFF, button) })
}

fn hollarm(d: u128, _: usize) -> Option<Info> {
    const B: [&str; 16] = [
        "", "Disarm", "Arm", "", "Ringtone/Alarm", "", "", "", "Ring", "Settings", "Leave settings", "Vibration sensitivity", "", "Volume", "", "",
    ];
    let d = d >> 2;
    let sum = (1..5).fold(0u8, |s, k| s.wrapping_add((d >> (8 * k)) as u8));
    if sum != d as u8 {
        return None;
    }
    sure(id(d >> 16 & 0xFFFFFF, named(d >> 8 & 15, &B)))
}

fn holtek(d: u128, _: usize) -> Option<Info> {
    if d >> 36 != 5 {
        return None;
    }
    // four buttons of four bits, 1010 = not pressed
    let pressed = (0..4).map(|k| (k + 1, d >> (4 * k) & 15)).find(|b| b.1 != 0xA);
    let button = pressed.map_or(String::new(), |(k, v)| match v {
        0xE => format!("{k} on"),
        0xB => format!("{k} off"),
        _ => format!("{k} ({v:X})"),
    });
    Some(id(reverse(d >> 16 & 0xFFFFF, 20), button))
}

fn ht12(d: u128, _: usize) -> Option<Info> {
    // pressed = 0. Some remotes have more than four buttons, or for other reasons a pattern for each. One press then
    // looks like several, so only a single 0 is a button's number.
    let keys = d & 15;
    let low: Vec<u32> = (0..4).filter(|k| keys >> (3 - k) & 1 == 0).collect();
    let button = if let [k] = low[..] { (k + 1).to_string() } else { format!("pattern {keys:04b}") };
    Some(Info { button, note: switches(d >> 4 & 0xFF, 8), ..Default::default() })
}

fn ht6p20(d: u128, _: usize) -> Option<Info> {
    (d & 15 == 5).then(|| id(d >> 6, hex(d >> 4 & 3)))
}

fn honeywell_wdb(d: u128, _: usize) -> Option<Info> {
    if (d >> 1).count_ones() as u128 & 1 != d & 1 {
        return None;
    }
    let what = ["", "motion sensor", "doorbell", ""][(d >> 20 & 3) as usize];
    let level = ["normal", "high", "high", "full"][(d >> 16 & 3) as usize];
    let mut n = format!("{what}, {level} alert");
    for (bit, t) in [(4, "secret knock"), (3, "relayed"), (1, "battery low")] {
        if d >> bit & 1 == 1 {
            n += ", ";
            n += t;
        }
    }
    Some(Info { note: n.trim_start_matches(", ").into(), ..id(d >> 28 & 0xFFFFF, "") })
}

fn hormann(d: u128, _: usize) -> Option<Info> {
    if d & 0xFE0_0000_0003 != 0xFE0_0000_0003 {
        return None;
    }
    sure(Info { button: hex(d >> 8 & 15), ..Default::default() })
}

fn ido(d: u128, n: usize) -> Option<Info> {
    let r = reverse(d, n);
    Some(id(r & 0xFFFFF, hex(r >> 20 & 15)))
}

fn linear(d: u128, _: usize) -> Option<Info> {
    note(switches(!d, 10))
}

fn linear_delta3(d: u128, _: usize) -> Option<Info> {
    note(switches(d, 8))
}

fn magellan(d: u128, _: usize) -> Option<Info> {
    if crc8(&(d as u32).to_be_bytes()[..3], 0x31, 0) != d as u8 {
        return None;
    }
    let r = reverse(d >> 8, 24);
    let (what, how) = (r >> 20 & 15, r >> 16 & 15);
    let event = match what {
        1..=3 => {
            let kind = ["door", "motion", "smoke"][what as usize - 1];
            format!("{kind} sensor: {}", named(how, &["closed", "alarm", "tamper"]))
        }
        4 => format!("remote: {}", named(how, &["arm", "button 1", "button 2"])),
        _ => format!("event {:02X}", r >> 16 & 0xFF),
    };
    sure(Info { note: event, ..id(r & 0xFFFF, "") })
}

fn mastercode(d: u128, _: usize) -> Option<Info> {
    Some(Info { button: hex(d >> 2 & 3), note: tristate(d >> 4, 8, 3, 2, 0), ..Default::default() })
}

fn nord_ice(d: u128, _: usize) -> Option<Info> {
    // bit 14 differs between the repeats of one press
    Some(Info { same: Some(d & !(1 << 14)), ..id((d >> 15) << 9 | d & 0x1FF, hex(d >> 9 & 15)) })
}

/// Phoenix hides the counter with two bytes of the message itself.
/// Three bytes that were the same at every press, the button with a small counter, and the XOR of
/// these four. With one remote it can't be told which of the first bits stand for the model.
fn philips_fan(d: u128, _: usize) -> Option<Info> {
    if d.to_be_bytes()[11..].iter().fold(0, |x, b| x ^ b) != 0 {
        return None;
    }
    let button = match d >> 10 & 0x3F {
        0x1F => "Light on",
        0x2F => "Light off",
        0x04 => "Power",
        0x10 => "Fan 1",
        0x2B => "Fan 2",
        0x27 => "Fan 3",
        0x08 => "Fan 4",
        0x20 => "Fan 5",
        0x23 => "Fan 6",
        0x1B => "WW (warm white)",
        0x19 => "NW (neutral white)",
        0x21 => "DW (daylight white)",
        0x14 => "Reverse",
        0x0C => "Sleep",
        0x07 => "1 hour",
        0x06 => "3 hours",
        0x05 => "6 hours",
        0x1C => "+",
        0x0A => "−",
        c => return sure(id(d >> 16, format!("{c:02X}"))),
    };
    // the two bits below count down by one per press
    sure(id(d >> 16, button))
}

fn phoenix(d: u128, n: usize) -> Option<Info> {
    let r = reverse(d, n + 4);
    let (key1, key2) = ((r >> 24) as u8, (r >> 16) as u8);
    let (mut hi, mut lo) = ((r >> 48) as u8, (r >> 40) as u8);
    for _ in 0..16 {
        let (top, low) = (hi & 0x80, lo & 1);
        lo = lo >> 1 | top;
        hi = hi << 1 | low;
        if top == 0 {
            hi ^= key1;
            lo = (lo ^ key2) & 0x7F;
        }
    }
    Some(Info { counter: Some((lo as u32) << 8 | hi as u32), ..id(r & 0xFFFF_FFFF, hex(r >> 32 & 15)) })
}

fn princeton(d: u128, _: usize) -> Option<Info> {
    // eight data bits when they come in pairs, else four
    Some(match d & 0xFF {
        b @ (0x30 | 0xC0 | 0x03 | 0x0C) => id(d >> 8, format!("{b:02X}")),
        b => id(d >> 4, hex(b & 15)),
    })
}

fn proteco(d: u128, _: usize) -> Option<Info> {
    Some(id(d >> 2, ["2", "3", "1", "4"][(d & 3) as usize]))
}

fn roger(d: u128, _: usize) -> Option<Info> {
    Some(Info { note: format!("end {:02X}", d & 0xFF), ..id(d >> 12, hex(d >> 8 & 15)) })
}

fn smc5326(d: u128, _: usize) -> Option<Info> {
    let b: Vec<_> = (0..4).filter(|k| d >> (7 - 2 * k) & 3 == 3).map(|k| (k + 1).to_string()).collect();
    Some(Info { button: b.join(" + "), note: tristate(d >> 9, 8, 3, 2, 0), ..Default::default() })
}

fn treadmill(d: u128, _: usize) -> Option<Info> {
    Some(id(d >> 17, format!("{:04X}", d >> 1 & 0xFFFF)))
}

fn dickert(d: u128, _: usize) -> Option<Info> {
    let user = tristate(d >> 16, 10, 3, 1, 0);
    let factory = tristate(d & 0xFFFF, 8, 3, 1, 0);
    // 10 doesn't exist
    (!user.contains('?') && !factory.contains('?')).then(|| Info { note: format!("{user}, factory code {}", &factory[9..]), ..Default::default() })
}

/// KeeLoq sends the encrypted part first and every number lowest bit first.
fn keeloq(d: u128, _: usize) -> Option<Info> {
    let r = reverse(d, 64);
    // all zeros or all ones is a misreading
    (r != 0 && r != u64::MAX as u128).then(|| id(r >> 32 & 0xFFF_FFFF, hex(r >> 60)))
}

fn hcs362(d: u128, _: usize) -> Option<Info> {
    let r = reverse(d >> 5, 64);
    // two CRC bits over the code and the battery bit
    let (mut c0, mut c1) = (0, 0);
    for k in 0..65 {
        let bit = if k < 64 { r >> k & 1 } else { d >> 4 & 1 };
        let next = c0 ^ bit;
        (c0, c1) = (next ^ c1, next);
    }
    if (d >> 3 & 1, d >> 2 & 1) != (c0, c1) {
        return None;
    }
    keeloq(d >> 5, 64)
}

fn jarolift(d: u128, _: usize) -> Option<Info> {
    let r = reverse(d >> 8, 64);
    let button = match r >> 60 {
        1 => "Learn".into(),
        2 => "Down".into(),
        4 => "Stop".into(),
        8 => "Up".into(),
        b => hex(b),
    };
    Some(Info { note: format!("channels {:02X}", reverse(d, 8)), ..id(r >> 32 & 0xFFF_FFFF, button) })
}

fn kinggates(d: u128, _: usize) -> Option<Info> {
    let r = reverse(d >> 36, 53);
    Some(id((r >> 5 & 0xFFFF_0000) | r & 0xFFFF, hex(r >> 17 & 15)))
}

fn alutech(d: u128, _: usize) -> Option<Info> {
    let code = (reverse(d >> 8, 64) as u64).to_le_bytes();
    if crc8(&code, 0x31, 0xFF) != reverse(d, 8) as u8 {
        return None;
    }
    sure(Info { note: "everything is encrypted".into(), ..Default::default() })
}

fn beninca(_: u128, _: usize) -> Option<Info> {
    note("everything is encrypted (AES)".into())
}

fn nice_flor(d: u128, n: usize) -> Option<Info> {
    let name = match n {
        72 => Some("Nice One"),
        112 => Some("Nice O-Code"),
        _ => None,
    };
    // the button is the first four bits, the next four hold it again, mixed with a repeat counter
    let same = (d >> (n - 52)) & !(0xF << 44);
    Some(Info { name, button: hex(d >> (n - 4) & 15), same: Some(same), ..Default::default() })
}

fn nero_radio(d: u128, n: usize) -> Option<Info> {
    let d = d >> (n - 56);
    let mut crc = 0u16;
    for k in [48, 40, 32] {
        crc = (0..8).fold(crc ^ (d >> k) as u16 & 0xFF, |c, _| if c & 1 == 1 { c >> 1 ^ 0xC9DA } else { c >> 1 });
    }
    crc ^= ((d >> 16 & 0xFF) << 8 | d >> 24 & 0xFF) as u16;
    let crc = u16::from_be_bytes(crc.to_be_bytes().map(u8::reverse_bits));
    Some(Info { sure: crc == d as u16, ..id(d >> 32 & 0xFFFFFF, hex(d >> 24 & 0xFF)) })
}

// ---------- the table

/// Clock of remotes with a fixed frequency.
const FIXED: (f32, f32) = (0.86, 1.16);

macro_rules! remote {
    ($name:literal, $used:literal, $rolling:expr, $order:expr, $zero:expr, $one:expr, $lead:expr, $last:expr, $bits:expr, $gap:expr, $clock:expr, $read:expr) => {
        Protocol {
            name: $name,
            used: $used,
            rolling: $rolling,
            pwm: Pwm { order: $order, zero: $zero, one: $one, lead: $lead, last: $last, bits: $bits, gap: $gap, clock: $clock },
            read: $read,
        }
    };
}

const FIX: bool = false;
const ROLL: bool = true;

/// Times in µs. Off-first formats have their start pulse at the end of the lead.
#[rustfmt::skip]
pub const PROTOCOLS: &[Protocol] = &[
    // name              used in               code  order  0               1               lead                                                                        last  bits              gap      clock          contents
    remote!("CAME",         "gates",            FIX,  OffOn, (320., 640.),   (640., 320.),   &[(OFF, 8500., LONG), (ON, 170., 470.)],                                     Stop, &[12, 18, 24, 25], 15040., FIXED,         came),
    remote!("Prastel",      "gates",            ROLL, OffOn, (320., 640.),   (640., 320.),   &[(OFF, 3800., LONG), (ON, 170., 470.)],                                     Stop, &[42],             0.,     FIXED,         prastel),
    remote!("Nice Flo",     "gates",            FIX,  OffOn, (700., 1400.),  (1400., 700.),  &[(OFF, 18000., LONG), (ON, 450., 950.)],                                    Stop, &[12, 24],         25200., FIXED,         constant),
    remote!("Gate TX",      "gates",            FIX,  OffOn, (350., 700.),   (700., 350.),   &[(OFF, 11700., LONG), (ON, 550., 1000.)],                                   Stop, &[24],             16450., FIXED,         gate_tx),
    remote!("Ansonic",      "gates",            FIX,  OffOn, (1111., 555.),  (555., 1111.),  &[(OFF, 15200., LONG), (ON, 435., 675.)],                                    Stop, &[12],             19425., FIXED,         ansonic),
    remote!("FAAC TM",      "gates",            FIX,  OffOn, (800., 400.),   (400., 800.),   &[(OFF, 9800., LONG), (ON, 280., 520.)],                                     Stop, &[12],             14000., FIXED,         faac_tm),
    remote!("Ditec GOL4",   "gates",            ROLL, OffOn, (1100., 400.),  (400., 1100.),  &[(OFF, 19800., LONG), (ON, 600., 1000.)],                                   Stop, &[54],             22000., FIXED,         ditec),
    remote!("Doitrand",     "gates",            FIX,  OffOn, (400., 1100.),  (1100., 400.),  &[(OFF, 20300., LONG), (ON, 600., 1250.)],                                   Stop, &[37],             24800., FIXED,         doitrand),
    remote!("V2 Phoenix",   "gates",            ROLL, OffOn, (853., 427.),   (427., 853.),   &[(OFF, 22600., LONG), (ON, 2160., 2960.)],                                  Stop, &[52],             25620., FIXED,         phoenix),
    remote!("Proteco",      "gates",            FIX,  OffOn, (440., 880.),   (880., 440.),   &[(OFF, 8100., LONG), (ON, 290., 590.)],                                     Stop, &[24],             9020.,  FIXED,         proteco),
    remote!("Dickert MAHS", "garage doors",     FIX,  OffOn, (400., 800.),   (800., 400.),   &[(OFF, 39500., LONG), (ON, 250., 550.)],                                    Stop, &[36],             44800., FIXED,         dickert),
    remote!("KingGates Stylo 4k", "gates",      ROLL, OffOn, (1100., 400.),  (400., 1100.),  &[(ON, 260., 540.), (OFF, 1900., 2500.), (ON, 520., 1080.)],                 Stop, &[89],             0.,     FIXED,         kinggates),
    remote!("Freezer",      "household",        FIX,  OffOn, (500., 250.),   (250., 500.),   &[(OFF, 7500., LONG), (ON, 120., 375.)],                                     Stop, &[24],             9000.,  (0.6, 1.35),   four_bit_button),
    remote!("Holtek",       "ceiling lamps, fans", FIX, OffOn, (430., 870.), (870., 430.),   &[(OFF, 11900., LONG), (ON, 330., 530.)],                                    Stop, &[40],             15480., (0.8, 1.25),   holtek),
    remote!("Holtek HT12X", "all kinds (encoder chip)", FIX, OffOn, (320., 640.), (640., 320.), &[(OFF, 5000., LONG), (ON, 120., 600.)],                                 Stop, &[12],             11520., (0.5, 1.7),    ht12),
    remote!("Holtek HT6P20B", "all kinds (encoder chip)", FIX, OffOn, (500., 1000.), (1000., 500.), &[(OFF, 4500., LONG), (ON, 200., 850.)],                              Stop, &[28],             11500., (0.54, 1.4),   ht6p20),

    remote!("Princeton",    "all kinds (PT2262, EV1527)", FIX, OnOff, (390., 1170.), (1170., 390.), &[(OFF, 2500., LONG)],                                                Stop, &[24],             12090., (0.25, 2.2),   princeton),
    remote!("SMC5326",      "gates (encoder chip)", FIX, OnOff, (300., 900.), (900., 300.),  &[(OFF, 3600., LONG)],                                                       Stop, &[25],             7500.,  (0.5, 1.6),    smc5326),
    remote!("Doorbell",     "doorbells",        FIX,  OnOff, (515., 1545.),  (1545., 515.),  &[(OFF, 5800., LONG)],                                                       Stop, &[32],             7210.,  FIXED,         constant),
    remote!("BETT",         "garage doors",     FIX,  OnOff, (340., 2000.),  (2000., 340.),  &[(OFF, 12700., LONG)],                                                      Bit,  &[18],             14960., FIXED,         bett),
    remote!("Clemsa",       "gates",            FIX,  OnOff, (385., 2695.),  (2695., 385.),  &[(OFF, 15900., LONG)],                                                      Bit,  &[18],             19635., FIXED,         clemsa),
    remote!("Allstar Firefly", "garage doors",  FIX,  OnOff, (600., 4000.),  (4000., 600.),  &[(OFF, 26000., LONG)],                                                      Bit,  &[18],             30000., FIXED,         bett),
    remote!("Elplast",      "gates",            FIX,  OnOff, (230., 1550.),  (1550., 230.),  &[(OFF, 10300., LONG)],                                                      Bit,  &[18],             12400., FIXED,         constant),
    remote!("Linear",       "garage doors (USA)", FIX, OnOff, (500., 1500.), (1500., 500.),  &[(OFF, 15800., LONG)],                                                      Bit,  &[10],             21000., FIXED,         linear),
    remote!("Linear Delta 3", "garage doors (USA)", FIX, OnOff, (2000., 2000.), (500., 3500.), &[(OFF, 31400., LONG)],                                                    Bit,  &[8],              35000., FIXED,         linear_delta3),
    remote!("Mastercode",   "gates",            FIX,  OnOff, (1072., 2145.), (2145., 1072.), &[(OFF, 13800., LONG)],                                                      Bit,  &[36],             16080., FIXED,         mastercode),
    remote!("Marantec 24",  "garage doors",     FIX,  OnOff, (1600., 2400.), (800., 3200.),  &[(OFF, 14300., LONG)],                                                      Bit,  &[24],             15200., FIXED,         four_bit_button),
    remote!("Roger",        "gates",            FIX,  OnOff, (500., 1000.),  (1000., 500.),  &[(OFF, 8100., LONG)],                                                       Bit,  &[28],             9500.,  FIXED,         roger),
    remote!("Nord Ice",     "household",        FIX,  OnOff, (270., 760.),   (760., 270.),   &[(OFF, 6900., LONG)],                                                       Bit,  &[33],             8200.,  FIXED,         nord_ice),
    remote!("Treadmill 37", "treadmills",       FIX,  OnOff, (300., 900.),   (900., 300.),   &[(OFF, 5400., LONG)],                                                       Bit,  &[37],             6000.,  FIXED,         treadmill),
    remote!("Feron",        "LED lamps",        FIX,  OnOff, (350., 750.),   (750., 350.),   &[(OFF, 3900., LONG)],                                                       Bit,  &[32],             0.,     FIXED,         feron),
    remote!("Gangqi",       "vehicle alarms",   FIX,  OnOff, (500., 1200.),  (1200., 500.),  &[(OFF, 1900., LONG)],                                                       Bit,  &[34],             2400.,  FIXED,         gangqi),
    remote!("Hay21",        "household",        FIX,  OnOff, (300., 700.),   (700., 300.),   &[(OFF, 3700., LONG)],                                                       Bit,  &[21],             4200.,  FIXED,         hay21),
    remote!("Hollarm",      "vehicle alarms",   FIX,  OnOff, (200., 1000.),  (200., 1600.),  &[(OFF, 2050., LONG)],                                                       Bit,  &[42],             2400.,  FIXED,         hollarm),
    remote!("Keyfinder",    "key finders",      FIX,  OnOff, (1200., 400.),  (400., 1200.),  &[(OFF, 3200., LONG)],                                                       Bit,  &[24],             4000.,  FIXED,         four_bit_button),
    remote!("Beninca ARC",  "gates",            ROLL, OnOff, (600., 300.),   (300., 600.),   &[(OFF, 7300., LONG)],                                                       Bit,  &[128],            9600.,  FIXED,         beninca),
    remote!("Dooya",        "blinds and screens", FIX, OnOff, (366., 733.),  (733., 366.),   &[(OFF, 6400., LONG), (ON, 4100., 5400.), (OFF, 1100., 1830.)],              Bit,  &[40],             8796.,  FIXED,         dooya),
    remote!("AOK",          "blinds and screens", FIX, OnOff, (280., 590.),  (590., 280.),   &[(ON, 4000., 6400.), (OFF, 440., 740.)],                                    Bit,  &[64, 65],         0.,     FIXED,         aok),
    remote!("FAAC SLH",     "gates",            ROLL, OnOff, (255., 595.),   (595., 255.),   &[(ON, 900., 1490.), (OFF, 900., 1490.)],                                    Bit,  &[64],             0.,     FIXED,         faac_slh),
    remote!("Honeywell doorbell", "doorbells, sensors", FIX, OnOff, (160., 320.), (320., 160.), &[(ON, 400., 560.), (OFF, 400., 560.)],                                  Bit,  &[48],             0.,     FIXED,         honeywell_wdb),
    remote!("Hörmann HSM",  "garage doors",     FIX,  OnOff, (500., 1000.),  (1000., 500.),  &[(ON, 7200., 16800.), (OFF, 300., 700.)],                                   Bit,  &[44],             0.,     FIXED,         hormann),
    remote!("iDo 117/111",  "vehicle alarms",   ROLL, OnOff, (450., 1450.),  (450., 450.),   &[(ON, 3700., 5300.), (OFF, 3700., 5300.)],                                  Bit,  &[48],             0.,     FIXED,         ido),
    remote!("Philips fan",  "ceiling fans with light", FIX, OnOff, (332., 730.), (725., 340.), &[(ON, 6300., 8400.), (OFF, 800., 1400.)],                          StopThenNext, &[40],     0.,     FIXED,         philips_fan),
    remote!("Magellan",     "alarm systems (Paradox)", FIX, OnOff, (400., 200.), (200., 400.), &[(ON, 900., 1500.), (OFF, 220., 600.)],                                   Stop, &[32],             0.,     FIXED,         magellan),
    remote!("Nero Sketch",  "blinds and screens", FIX, OnOff, (330., 660.),  (660., 330.),   &[(ON, 180., 480.), (OFF, 180., 480.), (ON, 1170., 1470.), (OFF, 180., 480.)], Bit, &[40],           0.,     FIXED,         constant),
    remote!("Nero Radio",   "blinds and screens", FIX, OnOff, (200., 400.),  (400., 200.),   &[(ON, 120., 280.), (OFF, 120., 280.), (ON, 720., 880.), (OFF, 120., 280.)], Bit,  &[56, 57],         0.,     FIXED,         nero_radio),
    remote!("Nice Flor-S",  "gates",            ROLL, OnOff, (500., 1000.),  (1000., 500.),  &[(ON, 1100., 1900.), (OFF, 1100., 1900.)],                                  Bit,  &[52, 72, 112],    0.,     FIXED,         nice_flor),
    remote!("KeeLoq",       "gates, garages, alarms, cars", ROLL, OnOff, (800., 400.), (400., 800.), &[(OFF, 80., 1000.), (ON, 80., 4200.), (OFF, 1600., 6500.)],          Bit,  &[64, 65, 66, 67], 0.,     (0.42, 1.5),   keeloq),
    remote!("HCS362",       "gates, garages, alarms", ROLL, OnOff, (560., 280.), (280., 560.), &[(OFF, 180., 420.), (ON, 180., 420.), (OFF, 2200., 3500.)],               Bit,  &[69],             0.,     (0.7, 1.4),    hcs362),
    remote!("Jarolift",     "blinds and screens", ROLL, OnOff, (800., 400.), (400., 800.),   &[(OFF, 230., 570.), (ON, 230., 570.), (OFF, 3000., 5000.)],                 Bit,  &[72],             0.,     FIXED,         jarolift),
    remote!("Alutech AT-4N", "gates, blinds",   ROLL, OnOff, (800., 400.),   (400., 800.),   &[(OFF, 260., 540.), (ON, 260., 540.), (OFF, 2600., 5400.)],                 Bit,  &[72],             0.,     FIXED,         alutech),
];
