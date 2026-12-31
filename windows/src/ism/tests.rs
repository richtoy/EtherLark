//! The three decoders on one band, and what the table leaves out. All numbers are invented.

use super::*;
use crate::home::Class;
use crate::home::tests::{Burst, tado_talk, transmit};
use crate::remote::tests::{lamp_presses, send, table};
use crate::sensor::tests::{citroen, nexus, on_air, thgr122n, tx29};
use crate::settings::{HiddenDevice, IsmFilter, Settings};

const RATE: u32 = 2_400_000;

fn receive(iq: &[C32], center: f64) -> IsmStatus {
    let mut rx = Receiver::new(RATE, center);
    // blocks of an odd size, so that messages fall across their borders
    for b in iq.chunks(60_013) {
        rx.process(b);
    }
    rx.finish()
}

/// Weather, a tyre and a remote at 433.92 MHz.
pub fn band_433() -> Vec<C32> {
    let press = |code| send(table("Princeton"), code, 24, 8);
    let list = [
        (-42_000.0, 0.3, 0.3, false, thgr122n()),
        (-42_000.0, 4.3, 0.3, false, thgr122n()),
        (120_000.0, 1.2, 0.2, false, nexus(0x5B, 215)),
        (120_000.0, 5.2, 0.2, false, nexus(0x5B, 216)),
        (-20_000.0, 2.2, 0.1, true, citroen(0x3141_5926)),
        (-20_000.0, 3.7, 0.1, true, citroen(0x3141_5926)),
        (73_000.0, 2.9, 0.3, false, press(0x7C5703)),
        (73_000.0, 6.0, 0.3, false, press(0x7C5703)),
    ];
    on_air(RATE as f64, 8.0, 0.01, &list)
}

/// Tado, Z-Wave and a weather sensor, seen from the middle of the 868 band.
pub fn band_868() -> Vec<C32> {
    let frame = |from, seq, to| crate::home::zwave::tests::frame(0xC0DE_0001, from, [0x41, seq], to, &[0x25, 1, 0xFF], true);
    let mut list = tado_talk(0.2, 7, 1, 2, 21);
    list.extend(tado_talk(1.2, 8, 2, 1, 0));
    list.extend([Burst::zwave(0.8, &frame(1, 1, 7), 2), Burst::zwave(1.8, &frame(1, 2, 8), 2)]);
    for b in &mut list {
        b.freq += home::FREQ as f64 - BANDS[1].1 as f64;
    }
    let mut iq = transmit(&list, RATE as f64, 4.0, 22.0, 5);
    // LaCrosse at 868.3 MHz
    for (x, y) in iq.iter_mut().zip(on_air(RATE as f64, 4.0, 0.0, &[(-500_000.0, 2.5, 1.0, true, tx29())])) {
        *x += y;
    }
    iq
}

fn list(rows: &[Row]) -> Vec<(Group, &'static str, u64)> {
    rows.iter().map(|r| (r.group, r.id.type_name, r.count)).collect()
}

#[test]
fn everything_at_433() {
    let s = receive(&band_433(), BANDS[0].1 as f64);
    // the tyre sensor has a short checksum: it counts from its second message on
    let expected = [
        (Group::Weather, "Nexus", 2),
        (Group::Weather, "Oregon THGR122N / THGR228N", 2),
        (Group::Tyre, "VDO Citroën", 1),
        (Group::Remote, "Princeton", 2),
    ];
    let rows = devices(&s);
    let got = list(&rows);
    assert!(expected.iter().all(|e| got.contains(e)), "{got:?}");
    assert_eq!(got.len(), 4, "{got:?}");
    // newest first, on one clock
    let all = messages(&s);
    assert!(all.windows(2).all(|w| w[0].at >= w[1].at));
    assert_eq!(all[0].id.type_name, "Princeton");
    assert!((all[0].at - 6.0).abs() < 0.6, "{}", all[0].at);
}

#[test]
fn everything_at_868() {
    let s = receive(&band_868(), BANDS[1].1 as f64);
    assert!(s.home.channels.iter().all(|c| c.in_band));
    let rows = devices(&s);
    let types: Vec<_> = rows.iter().map(|r| r.id.type_name).collect();
    assert_eq!(types, ["Tado", "Tado", "Z-Wave", "LaCrosse TX29"], "{:?}", list(&rows));
}

/// Hiding a device takes away its rows and what is sent to it, and nothing else.
#[test]
fn hiding() {
    let s = receive(&band_868(), BANDS[1].1 as f64);
    let all = messages(&s);
    let mut f = IsmFilter::default();
    assert!(all.iter().all(|r| f.shows(r)));

    let tado = devices(&s)[0].id.clone();
    f.devices.push(HiddenDevice { type_name: "Tado".into(), mark: tado.mark().unwrap(), label: String::new() });
    assert!(all.iter().all(|r| f.shows(r) != (r.id == tado || r.other.as_ref() == Some(&tado))));
    assert_eq!(devices(&s).iter().filter(|r| !f.shows(r)).count(), 1);

    let mut f = IsmFilter::default();
    f.types.insert("LaCrosse TX29".into());
    f.home = false;
    assert!(devices(&s).iter().all(|r| !f.shows(r)));

    let f = IsmFilter { wake_ups: false, confirmations: false, ..Default::default() };
    assert!(all.iter().filter(|r| f.shows(r)).all(|r| !matches!(r.item, Item::Packet(p) if p.class != Class::Message)));
}

/// The settings keep the filters, but not the number of a device. Its mark must be the same in later versions.
#[test]
fn saved_without_numbers() {
    let id = Id { type_name: "Citroën", key: Some("31415926/0".into()) };
    let m = Message { name: "KeeLoq", rolling: true, code: 0xABCDEF, bits: 64, ..Default::default() };
    assert_eq!(press_row(&m).id.mark(), None);
    assert_eq!(id.mark(), Some(MARK));

    let mut s = Settings::default();
    s.ism.filter.devices.push(HiddenDevice { type_name: "Citroën".into(), mark: MARK, label: "Citroën".into() });
    s.ism.filter.tyres = false;
    let text = serde_json::to_string(&s).unwrap();
    assert!(!text.contains("31415926"));
    assert_eq!(Settings::read(&text), Some((s, true)));
}
const MARK: u16 = 7497;

/// Buttons of one remote are one device, also when only its switches tell which remote it is.
#[test]
fn one_remote_four_buttons() {
    let press = |code: u128| {
        let info = (table("Holtek HT12X").read)(code, 12).unwrap();
        Message { name: "Holtek HT12X", bits: 12, code, info, ..Default::default() }
    };
    let mut s = IsmStatus::default();
    s.remote.messages = [0xA57, 0xA5B, 0xA5D, 0xA5E].map(press).into();
    assert_eq!(list(&devices(&s)), [(Group::Remote, "Holtek HT12X", 4)]);
    s.remote.messages.push_back(press(0xA6E));
    assert_eq!(devices(&s).len(), 2, "other switches: another remote");
}

/// A remote that looks like a sensor, at the same time and place.
#[test]
fn sensor_or_remote() {
    let s = receive(&band_433(), BANDS[0].1 as f64);
    let oregon = s.heard.iter().find(|h| h.sensor.name.starts_with("Oregon")).unwrap();
    let mut m = Message { name: "Princeton", bits: 24, at: oregon.first, last: oregon.sensor.last, freq_hz: oregon.sensor.freq_hz, ..Default::default() };
    assert!(is_sensor(&m, &s.heard));
    m.freq_hz += 300e3;
    assert!(!is_sensor(&m, &s.heard), "elsewhere");
    m.freq_hz -= 300e3;
    m.info.sure = true;
    m.info.serial = Some(1);
    assert!(!is_sensor(&m, &s.heard), "with a checksum of its own");
}

#[test]
fn bands() {
    assert_eq!((preset(434_000_000), preset(868_300_000), preset(345_000_000)), (433_920_000, 868_800_000, 345_000_000));
}

/// The lamp remote at 2.4 GHz, where the other decoders rest.
#[test]
fn lamps() {
    let s = receive(&lamp_presses(RATE as f64), BANDS[4].1 as f64);
    assert_eq!(list(&devices(&s)), [(Group::Remote, remote::lamp::NAME, 2)]);
    assert!(s.home.channels.is_empty() && !has_smart_home(BANDS[4].1) && has_smart_home(BANDS[1].1));
    assert!(reaches(SourceKind::HackRf, BANDS[4].1) && !reaches(SourceKind::RtlSdr, BANDS[4].1) && reaches(SourceKind::RtlSdr, BANDS[1].1));
}

/// Writes both bands as recordings, for a try-out and screenshots, and measures the time decoding takes:
/// `ISM_DEMO=dir cargo test --release ism_demo -- --ignored --nocapture`
#[test]
#[ignore]
fn ism_demo() {
    let dir = std::env::var("ISM_DEMO").unwrap();
    for (iq, f, gain) in [(band_433(), BANDS[0].1, 100.0), (band_868(), BANDS[1].1, 12.0)] {
        let t = std::time::Instant::now();
        let s = receive(&iq, f as f64);
        println!("{f}: {:.0} % of real time", t.elapsed().as_secs_f64() / s.now * 100.0);
        let raw: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|v| (v * gain + 127.5).round().clamp(0.0, 255.0) as u8).collect();
        std::fs::write(format!("{dir}/ism_{f}Hz_{RATE}sps.cu8"), raw).unwrap();
    }
}
