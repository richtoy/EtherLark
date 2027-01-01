//! Inside a packet of the oldest Wi-Fi still in use, 802.11b (DSSS), at 1 or 2 Mbit/s. Of the
//! faster ones (5.5 and 11 Mbit/s) the app reads only the header.
//!
//! ```text
//!  | 128 × 1 | start mark | header        | message        |   1 bit per µs, each as 11 "chips"
//!  | 128 µs  | 16 µs      | 48 µs         |                |   (the message at 2 Mbit/s: 2 bits)
//! ```

use super::*;
use crate::dsp::wifi::parse_mac;
use rfa_wireless::example::{beacon_psdu, dsss_packet};
use rfa_wireless::wifi::dsss_explain;

/// Samples per µs.
const US: usize = 20;
/// The decoder wants a packet from 2 µs before its start.
const PRE: usize = 40;
/// Shown of the message, in µs.
const SHOWN: f32 = 60.0;

/// A made-up printer that announces itself.
pub fn example() -> Option<Story> {
    let psdu = beacon_psdu("Old printer", [0x02, 0x5A, 0x10, 0x20, 0x30, 0x41], 6);
    let x = dsss_packet(&psdu, false, 28_000.0, 14.0, 0.3, 4);
    let noise = db(power(&x[..1900]));
    story(&x, 2000, noise, 8.0, 0.0)
}

/// `x`: the packet, starting about at sample `start`, with some 50 µs before it. `at`: when that
/// is, in seconds.
pub fn story(x: &[C32], start: usize, noise_db: f32, threshold_db: f32, at: f64) -> Option<Story> {
    let from = start.checked_sub(PRE)?;
    let (f, t) = dsss_explain(&x[from..])?;
    let (preamble, header) = if f.short_preamble { (72.0, 24.0) } else { (144.0, 48.0) };
    // where it really starts: the header's place is known to a fraction of a µs
    let begin = (from as f32 + (t.symbol_at[t.header_symbol] - preamble) * US as f32).max(0.0) as usize;
    let head = preamble + header;
    let whole = head + f.length_us as f32;
    let shown = whole.min(head + SHOWN);
    let before = begin.min(5 * US);
    let end = (begin + ((shown + 5.0) * US as f32) as usize).min(x.len());
    let mut strip = Strip::new(
        &x[begin - before..end],
        -(before as f32) / US as f32,
        US as f32,
        "µs",
        &[
            ("Wake-up", 0.0, preamble - 16.0),
            ("Start mark", preamble - 16.0, preamble),
            ("Header", preamble, head),
            ("Message", head, shown),
        ],
    );
    strip.until = (shown < whole).then_some(whole);
    let signal = db(power(&x[begin..end]));
    let mac = f.fcs_ok.then(|| parse_mac(&f.psdu)).flatten();
    let slow = f.rate_kbps <= 2000;
    let mbps = f.rate_kbps as f32 / 1000.0;

    let mut pages = vec![super::arrival(
        &x[begin - before..end],
        Unit::us(US as f64 * 1e6),
        "Wi-Fi packet",
        whole,
        &Arrival { signal_db: signal, noise_db, threshold_db: Some(threshold_db) },
    )
    .source("nativewireless/rust/src/wifi.rs", "WifiReceiver::process")];

    // ---- the chips
    let n = 12 * 22;
    let peak = t.match_at.iter().copied().fold(1e-9, f32::max);
    let near: Vec<f32> = t.match_at.iter().take(n).map(|v| v / peak).collect();
    let mean = t.timing.iter().sum::<f32>() / 22.0;
    let best = t.timing.iter().copied().fold(0.0, f32::max);
    pages.push(Page {
        title: "Find the chip pattern",
        part: Some(0),
        pictures: vec![
            picture(
                "Likeness to the known pattern, 12 bits long",
                Drawn::Graph(Graph::of(near, (0.0, 12.0), "µs", "of the best").range(0.0, 1.15)),
            ),
            picture(
                "The same, added up over 44 bits: 22 possible places",
                Drawn::Graph(Graph::of(t.timing.iter().map(|v| v / best).collect(), (0.0, 1.0), "µs", "of the best").range(0.0, 1.15).bars()),
            ),
        ],
        short: "Every bit is sent as the same pattern of eleven short pieces, called chips. That makes the \
                signal eleven times as wide as it needs to be. The app slides its own copy of the pattern \
                along. Once per bit it fits, and there is a peak, even when noise hides the signal. That \
                also tells where each bit begins."
            .into(),
        curious: vec![
            "The Barker sequence, + − + + − + + + − − −, at 11 million chips a second. Its likeness to a \
             shifted copy of itself is at most 1/11."
                .into(),
            format!("The peak stands {:.1} times above the average of all places.", best / mean.max(1e-9)),
            "Adding up the eleven chips gives 10 dB: noise and echoes don't have the pattern, so they add up badly.".into(),
            source("nativewireless/rust/src/wifi.rs", "acquire"),
        ],
    });

    // ---- turns
    let turns = |a: usize, b: usize| -> Vec<C32> {
        (a.max(1)..b.min(t.symbols.len())).map(|i| t.symbols[i] * t.symbols[i - 1].conj()).collect()
    };
    let known = turns(1, t.header_symbol + header as usize);
    let size = (known.iter().map(|v| v.norm()).sum::<f32>() / known.len().max(1) as f32).max(1e-12);
    let dots = |v: &[C32], places: Vec<(C32, String)>| {
        Drawn::Dots(Dots {
            dots: v.iter().map(|&v| (v / size, POINT)).collect(),
            places,
            range: 1.4,
            arrows: false,
        })
    };
    let place = |re: f32, im: f32, name: &str| (C32::new(re, im), name.to_string());
    let raw: Vec<C32> = t.symbols[2..t.symbols.len().min(50)].to_vec();
    let raw_size = raw.iter().map(|v| v.norm()).fold(1e-9, f32::max);
    // by how much the arrow drifts from bit to bit
    let drift = known.iter().map(|v| if v.re < 0.0 { -*v } else { *v }).sum::<C32>().arg();
    pages.push(Page {
        title: "Watch the turns",
        part: Some(0),
        pictures: vec![
            picture(
                "One arrow's tip per bit: they wander round",
                Drawn::Dots(Dots {
                    dots: raw.iter().map(|&v| (v / raw_size, POINT)).collect(),
                    range: 1.2,
                    ..Default::default()
                }),
            ),
            picture("Each compared with the one before", dots(&known, vec![place(1.0, 0.0, "0"), place(-1.0, 0.0, "1")])),
        ],
        short: "The sender turns its arrow by half a turn for a 1 and leaves it for a 0. Because sender and \
                receiver are not tuned exactly alike, the arrow also wanders round slowly. So the app doesn't \
                look at where it points, but only at how it changed since the bit before."
            .into(),
        curious: vec![
            "Differential phase shift keying (DBPSK): the information is in the phase difference.".into(),
            format!(
                "The arrow drifts {:+.1}° per bit, so the tuning is {:+.1} kHz off.",
                drift.to_degrees(),
                drift / std::f32::consts::TAU * 1e3
            ),
            if f.rate_kbps == 2000 {
                "In this packet's message the arrow makes quarter turns too: four possibilities, so 2 bits each \
                 time."
                    .into()
            } else {
                "At 2 Mbit/s the message uses quarter turns too, for 2 bits each time.".to_string()
            },
            source("nativewireless/rust/src/wifi.rs", "demod_dsss"),
        ],
    });

    // ---- start mark
    let hard: Vec<bool> = (1..t.header_symbol).map(|i| (t.symbols[i] * t.symbols[i - 1].conj()).re < 0.0).collect();
    // undone scrambling: each bit was mixed with those sent 4 and 7 before it
    let clear: Vec<bool> = (0..hard.len()).map(|i| i >= 7 && hard[i] ^ hard[i - 4] ^ hard[i - 7]).collect();
    let last = hard.len().saturating_sub(48);
    let mark = hard.len() - 16 - last;
    let color = |i: usize| if i >= mark { SECOND } else { TEXT };
    pages.push(Page {
        title: "Find the start mark",
        part: Some(1),
        pictures: vec![
            picture("The bits as sent (mixed)", bits(&hard[last..], 8, 2, |_| TEXT)),
            picture("Unmixed: an even row, then the mark", bits(&clear[last..], 8, 2, color)),
        ],
        short: format!(
            "Before sending, the bits are mixed so that there are never long rows of equal ones. The app undoes \
             that. What appears is a long row of {}, and then a mark of 16 bits that every receiver knows. \
             After it the header begins.",
            if f.short_preamble { "zeros" } else { "ones" }
        ),
        curious: vec![
            "The scrambler (x⁷ + x⁴ + 1) mixes every bit with those sent 4 and 7 earlier. The receiver needs \
             no key and no starting point: after 7 bits it is in step."
                .into(),
            format!(
                "The mark is F3A0 (hexadecimal), sent backwards when the {} preamble is used.",
                if f.short_preamble { "short, as here," } else { "short" }
            ),
            source("nativewireless/rust/src/wifi.rs", "demod_dsss"),
        ],
    });

    // ---- header
    let hb = &t.header_bits;
    let text = |a: usize, b: usize| hb[a..b].iter().map(|b| b.to_string()).collect::<String>();
    let rest = t.data_symbol;
    pages.push(Page {
        title: "Read the header",
        part: Some(2),
        pictures: vec![
            picture(
                "The header's turns",
                dots(
                    &turns(t.header_symbol, rest),
                    if f.short_preamble {
                        vec![place(1.0, 0.0, "00"), place(0.0, 1.0, "01"), place(-1.0, 0.0, "11"), place(0.0, -1.0, "10")]
                    } else {
                        vec![place(1.0, 0.0, "0"), place(-1.0, 0.0, "1")]
                    },
                ),
            ),
            picture(
                "The 48 bits they carry",
                Drawn::Rows(vec![
                    row(text(0, 8), "speed", format!("{mbps} Mbit/s")),
                    row(text(8, 16), "options", "how the fast kinds are sent"),
                    row(text(16, 32), "length", format!("{} millionths of a second", f.length_us)),
                    row(text(32, 48), "check", "correct"),
                ]),
            ),
        ],
        short: if slow {
            format!(
                "The header says how the message is sent: at {mbps} Mbit/s, for {} millionths of a second. A \
                 checksum of its own guards it.",
                f.length_us
            )
        } else {
            format!(
                "The header says that the message comes at {mbps} Mbit/s, in {} millionths of a second. That \
                 needs another kind of pattern, which this app doesn't read, so it stops here.",
                f.length_us
            )
        },
        curious: vec![
            "All fields are sent with their smallest bit first. The speed counts in steps of 100 kbit/s.".into(),
            "The check is a CRC-16 over the 32 bits before it.".into(),
            "Even at the lowest speed the preamble and header take 192 µs. That is why the newer kinds of \
             Wi-Fi, whose start takes 20 µs, are so much more efficient with small packets."
                .into(),
            source("nativewireless/rust/src/wifi.rs", "after_sfd"),
        ],
    });
    if slow {
        pages.push(super::wifi_message(&f.psdu, mac.as_ref(), f.fcs_ok, 3));
    }
    Some(Story {
        name: mac.as_ref().map_or("802.11b", |m| m.name).into(),
        says: mac.and_then(|m| m.ssid).map(secret).unwrap_or_default(),
        at,
        strength_db: Some(signal - noise_db),
        complete: f.fcs_ok,
        strip,
        pages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_packet() {
        let s = example().unwrap();
        s.check();
        assert!(s.complete);
        assert_eq!((s.name.as_str(), s.pages.len()), ("Beacon", 6));
        let all = s.texts(false);
        assert!(all.contains("Old printer") && all.contains("1 Mbit/s"));
        assert!(all.contains("1111111111111111".chunks8().as_str()), "{all}");
        assert!(!s.texts(true).contains("Old printer"));
        assert!(!s.texts(true).contains("5A:10"));
    }

    trait Chunks {
        fn chunks8(&self) -> String;
    }
    impl Chunks for str {
        /// in groups of 8, as the page shows bits
        fn chunks8(&self) -> String {
            self.as_bytes().chunks(8).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join(" ")
        }
    }

    /// Somebody's data stays hidden.
    #[test]
    fn data_is_not_shown() {
        let mut data = vec![0x08, 0x02, 0, 0];
        data.extend([2u8; 18]);
        data.extend([0, 0]);
        data.extend(b"a secret");
        data.extend(rfa_wireless::wifi::crc32(&data).to_le_bytes());
        let x = dsss_packet(&data, true, 0.0, 20.0, 0.0, 2);
        let s = story(&x, 2000, -40.0, 8.0, 0.0).unwrap();
        s.check();
        assert!(s.complete);
        let all = s.texts(false);
        assert!(all.contains("not shown"));
        // "a se" in bytes
        assert!(!all.contains("61207365") && !all.contains("a secret"));
    }
}
