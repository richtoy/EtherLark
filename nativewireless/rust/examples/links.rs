//! Lists the Bluetooth Low Energy connections in recordings (.cs8, 20 MS/s):
//! `links <file.cs8> <centre MHz> [file MHz ...]`. Prints link details only, never contents.

use rfa_wireless::C32;
use rfa_wireless::bleconn::{Receiver, Table, fmt_addr, kind_name};
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    for a in args.chunks_exact(2) {
        let (data, mhz) = (std::fs::read(&a[0]).expect("file"), a[1].parse().expect("MHz"));
        let (mut rx, mut table) = (Receiver::new(mhz), Table::default());
        let mut lengths: BTreeMap<(u32, Option<&str>, usize), u32> = BTreeMap::new();
        let mut spent = 0.0;
        rx.trace = Some(Vec::new());
        let mut starts: BTreeMap<u32, Vec<f64>> = BTreeMap::new();
        for block in data.chunks(262_144) {
            let x: Vec<C32> = block
                .chunks_exact(2)
                .map(|v| C32::new(v[0] as i8 as f32 / 128.0, v[1] as i8 as f32 / 128.0))
                .collect();
            let (t, mut found) = (std::time::Instant::now(), Vec::new());
            rx.process(&x, &mut found);
            spent += t.elapsed().as_secs_f64();
            for p in &found {
                table.add(p, 0.0);
                starts.entry(p.addr).or_default().push(p.t_us);
                let kind = p.crc_ok.then(|| kind_name(p.llid, p.bytes));
                *lengths.entry((p.addr, kind, p.bytes)).or_default() += 1;
            }
        }
        let seconds = data.len() as f64 / 40e6;
        println!(
            "\n{} at {mhz} MHz: {seconds:.1} s, load {:.0} %, noise {:.0} dBFS",
            a[0],
            spent / seconds * 100.0,
            rx.noise_db()
        );
        for c in table.connections(seconds) {
            println!(
                "{} {}M  good {} bad {}  data from central {} peripheral {} (max {}/s)  dBFS {:.0?} / {:.0?}  interval {:?} ms  {} channels  {:+.0} kHz",
                fmt_addr(c.addr), 1 + c.fast as u8, c.packets, c.bad, c.data[0], c.data[1], c.max_data_per_s,
                c.central_db, c.peripheral_db, c.interval_ms, c.channels, c.cfo_khz
            );
            let kinds = lengths.iter().filter(|l| l.0.0 == c.addr);
            let text: Vec<String> = kinds
                .map(|((_, k, len), n)| format!("{} {len} B: {n}", k.unwrap_or("bad CRC")))
                .collect();
            println!("    {}", text.join(", "));
        }
        // DIAG: bursts at the times of a connection's meetings that weren't read
        let trace = rx.trace.take().unwrap();
        for c in table.connections(seconds).iter().filter(|c| c.packets > 40) {
            let own = &starts[&c.addr];
            let mut stages = [0; 6];
            let mut read = 0;
            let mut shown = 0;
            let mut last = 0.0;
            for &(t, mhz, steps, db, stage, got) in &trace {
                let k = own.partition_point(|&s| s < t);
                let near = [k.wrapping_sub(1), k];
                let near = near.iter().filter_map(|&k| own.get(k));
                let Some(&m) = near.min_by(|a, b| (*a - t).abs().total_cmp(&(*b - t).abs())) else { continue };
                let off = (t - m) - ((t - m) / 7500.0).round() * 7500.0;
                if got == c.addr {
                    read += 1;
                } else if (-22.0..12.0).contains(&off) && stage > 1 && !trace.iter().any(|o| (o.0 - t).abs() < 70.0 && o.1 != mhz && o.3 > db + 6.0) {
                    stages[stage as usize] += 1;
                    if shown < 20 {
                        shown += 1;
                        println!("      {:9.0} (+{:6.0}) {mhz} MHz {steps} steps {db:.0} dB stage {stage} off {off:.0} got {got:08X}", t, t - last);
                    }
                    last = t;
                }
            }
            println!("    {:08X}: {read} read, missed by stage {stages:?}", c.addr);
        }
    }
}
