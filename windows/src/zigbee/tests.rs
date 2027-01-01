use super::example::*;
use super::*;
use crate::explain::noise::{Rng, noise};

/// The made-up evening on channel 20 (2450 MHz), and a neighbour's poll on channel 21.
pub fn band(seconds: f64) -> (Vec<C32>, u32, f64) {
    band_of(seconds, 0)
}

fn band_of(seconds: f64, round: u8) -> (Vec<C32>, u32, f64) {
    let (rate, center) = (RATE, tune(20, 0) as f64);
    let mut x = noise((rate as f64 * seconds) as usize, 0.02, &mut Rng(21));
    for (at, from, f) in evening(round).into_iter().filter(|e| e.0 + 0.005 < seconds) {
        // each its own strength and frequency error
        let (level, off) = match from {
            BRIDGE => (0.12, 11e3),
            KITCHEN => (0.07, -18e3),
            HALL => (0.03, 42e3),
            _ => (0.05, 3e3),
        };
        transmit(&mut x, rate as f64, at, freq(20) - center + off, level, &f, off / 2450.0);
    }
    transmit(&mut x, rate as f64, 0.2003, freq(21) - center, 0.05, &poll(0x3C4D, 0x0D0E, 0, 8 + round), 0.0);
    (x, rate, center)
}

fn run(x: &[C32], rate: u32, center: f64) -> ZigbeeStatus {
    let mut d = Decoder::default();
    for b in x.chunks(131_072) {
        d.process(b, rate, center);
    }
    d.snapshot()
}

#[test]
fn an_evening_at_home() {
    let (x, rate, center) = band(1.4);
    let s = run(&x, rate, center);
    let of = |n: u16| s.devices.iter().find(|d| d.device == Device { network: PAN, address: Address::Short(n) }).unwrap();
    let list: Vec<_> = s.packets.iter().rev().map(|p| (p.channel, p.what, p.relays.len(), p.repeats, p.confirmed)).collect();
    assert_eq!(
        list.iter().filter(|p| p.1 != "Confirmation").copied().collect::<Vec<_>>(),
        [
            (20, "Hello, neighbours", 0, 0, false),
            (20, "Anything for me?", 0, 0, true),
            (20, "Message", 1, 0, true),
            (21, "Anything for me?", 0, 0, false),
            (20, "Message", 2, 0, false),
            (20, "Message", 0, 1, true),
            (20, "Message", 0, 0, true),
            (20, "Anything for me?", 0, 0, true),
            (20, "Hello, neighbours", 0, 0, false),
        ],
        "{list:#?}"
    );
    assert_eq!(s.received as usize, evening(0).len() + 1);
    assert_eq!(s.packets.iter().filter(|p| p.class == Class::Confirmation && p.from.is_none()).count(), 0);

    let (bridge, kitchen, hall, dimmer) = (of(BRIDGE), of(KITCHEN), of(HALL), of(DIMMER));
    assert_eq!((bridge.messages, bridge.repeats, bridge.asked, bridge.confirmed), (2, 1, 1, 1));
    assert_eq!((kitchen.messages, kitchen.relayed, kitchen.router), (0, 2, true));
    assert_eq!((hall.messages, hall.relayed), (1, 1));
    assert_eq!((dimmer.messages, dimmer.polls, dimmer.role()), (1, 2, "sleeps (battery)"));
    assert!((dimmer.poll_every.unwrap() - 1.0).abs() < 0.01);
    assert!((hall.offset - 42e3).abs() < 2e3 && bridge.snr_db > hall.snr_db + 8.0);
    assert_eq!((bridge.maker(), bridge.long), (Some("Philips Hue"), Some(long(BRIDGE))));

    assert_eq!(s.networks.len(), 2);
    let n = &s.networks[0];
    assert_eq!((n.number, n.channel, n.family, n.devices, n.maker), (PAN, 20, Family::Zigbee, 4, Some("Philips Hue")));
    let c = &s.channels[(20 - 11) as usize];
    assert!(c.now && c.broken == 0 && (c.airtime - c.busy).abs() < c.airtime * 0.1, "{c:?}");
    assert_eq!(s.channels.iter().filter(|c| c.now).map(|c| c.number).collect::<Vec<_>>(), [19, 20, 21, 22]);
}

#[test]
fn channels_and_tuning() {
    assert_eq!((freq(11), freq(26), nearest(2_449_000_000)), (2405e6, 2480e6, 20));
    let mut all: Vec<u8> = (0..STEPS).flat_map(|k| received(tune(ALL, k) as f64, RATE)).collect();
    all.dedup();
    assert_eq!(all, CHANNELS.collect::<Vec<_>>());
    for c in CHANNELS {
        assert!(received(tune(c, 0) as f64, RATE).any(|x| x == c));
    }
}

/// Another frequency in the middle: what was known stays.
#[test]
fn goes_on_after_a_retune() {
    let (x, rate, center) = band(0.25);
    let mut d = Decoder::default();
    d.process(&x, rate, center);
    let first = d.snapshot();
    d.process(&noise(1_000_000, 0.02, &mut Rng(2)), rate, tune(ALL, 0) as f64);
    d.process(&x, rate, center);
    let s = d.snapshot();
    assert_eq!(s.devices.len(), first.devices.len());
    assert!(s.packets.iter().zip(s.packets.iter().skip(1)).all(|(a, b)| a.start > b.start));
    assert_eq!(s.received, 2 * first.received);
    // a rate that doesn't fit
    d.process(&x[..1000], 2_400_000, center);
    assert!(!d.snapshot().rate_ok);
}

/// Writes the evening as a recording, for trying out the window:
/// `ZIGBEE_DEMO=folder cargo test zigbee_demo -- --ignored`
#[test]
#[ignore]
fn zigbee_demo() {
    let Ok(dir) = std::env::var("ZIGBEE_DEMO") else { return };
    // (six presses of the dimmer)
    let (_, rate, center) = band(0.001);
    let raw: Vec<u8> = (0..6u8).flat_map(|round| band_of(1.5, round).0).flat_map(|v| [v.re, v.im]).map(|v| (v * 127.0).round().clamp(-127.0, 127.0) as i8 as u8).collect();
    std::fs::write(format!("{dir}/zigbee_{}Hz_{rate}sps.cs8", center as u64), raw).unwrap();
}
