//! MPEG transport stream: PID statistics and the DVB service information tables that tell what
//! a multiplex carries.
//!
//! * PAT (PID 0x0000, table 0x00): programme numbers and their PMT PIDs, transport_stream_id
//! * SDT (PID 0x0011, table 0x42 = this multiplex): service names, providers, types, scrambling
//! * NIT (PID 0x0010, table 0x40 = this network): network name and, in the cable delivery
//!   system descriptors, the frequency / QAM / symbol rate of *every* multiplex of the network
//!
//! Sections can span several packets: each PID gets an assembler that follows
//! payload_unit_start_indicator and the pointer field, and checks the CRC-32 of each section.

use std::collections::{BTreeMap, BTreeSet, HashMap};

/// Well-known PIDs.
pub const PID_PAT: u16 = 0x0000;
pub const PID_NIT: u16 = 0x0010;
pub const PID_SDT: u16 = 0x0011;
pub const PID_TDT: u16 = 0x0014;
/// DOCSIS downstream data travels in MPEG-TS on this PID (DOCSIS 3.0 SC-QAM, J.83 Annex A/B).
pub const PID_DOCSIS: u16 = 0x1FFE;
pub const PID_NULL: u16 = 0x1FFF;

/// MPEG-2 CRC-32 (poly 0x04C11DB7, init all ones, no reflection). A section including its
/// CRC field gives 0.
pub fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04C1_1DB7
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// DVB text (EN 300 468 Annex A): an optional character-table byte, then the text. Handles the
/// common cases: default table (ISO 6937), ISO 8859-x via
/// 0x01–0x0B / 0x10, UTF-8 via 0x15; emphasis and control codes are dropped, 0x8A is a line
/// break.
pub fn dvb_text(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    let (body, utf8) = match b[0] {
        0x15 => (&b[1..], true),
        0x10 if b.len() >= 3 => (&b[3..], false),
        0x01..=0x0B | 0x11..=0x14 => (&b[1..], false),
        0x1F if b.len() >= 2 => (&b[2..], false),
        _ => (b, false),
    };
    if utf8 {
        return String::from_utf8_lossy(body).into_owned();
    }
    if b[0] >= 0x20 {
        return iso6937(body);
    }
    let mut s = String::new();
    for &c in body {
        match c {
            0x8A => s.push(' '),
            0x00..=0x1F | 0x7F..=0x9F => {}
            _ => s.push(c as char), // Latin-1 code point
        }
    }
    s.trim().to_string()
}

/// Text in the default DVB character table: ISO 6937 with the euro sign at 0xA4 (EN 300 468
/// figure A.1). An accent (0xC1-0xCF) is a byte of its own, in front of its letter.
fn iso6937(b: &[u8]) -> String {
    // 0xA0-0xFF; spaces for the unused codes and the accents
    const HIGH: &str = concat!(
        " ¡¢£€¥ §¤‘“«←↑→↓",
        "°±²³×µ¶·÷’”»¼½¾¿",
        "                ",
        "―¹®©™♪¬¦    ⅛⅜⅝⅞",
        "ΩÆĐªĦ ĲĿŁØŒºÞŦŊŉ",
        "ĸæđðħıĳŀłøœßþŧŋ ",
    );
    // the letters each accent goes with, and the results in the same order
    const ACCENTS: [(u8, &str, &str); 13] = [
        (0xC1, "AEIOUaeiou", "ÀÈÌÒÙàèìòù"),
        (0xC2, "ACEILNORSUYZaceilnorsuyz", "ÁĆÉÍĹŃÓŔŚÚÝŹáćéíĺńóŕśúýź"),
        (0xC3, "ACEGHIJOSUWYaceghijosuwy", "ÂĈÊĜĤÎĴÔŜÛŴŶâĉêĝĥîĵôŝûŵŷ"),
        (0xC4, "AINOUainou", "ÃĨÑÕŨãĩñõũ"),
        (0xC5, "AEIOUaeiou", "ĀĒĪŌŪāēīōū"),
        (0xC6, "AGUagu", "ĂĞŬăğŭ"),
        (0xC7, "CEGIZcegz", "ĊĖĠİŻċėġż"),
        (0xC8, "AEIOUYaeiouy", "ÄËÏÖÜŸäëïöüÿ"),
        (0xCA, "AUau", "ÅŮåů"),
        (0xCB, "CGKLNRSTcgklnrst", "ÇĢĶĻŅŖŞŢçģķļņŗşţ"),
        (0xCD, "OUou", "ŐŰőű"),
        (0xCE, "AEIUaeiu", "ĄĘĮŲąęįų"),
        (0xCF, "CDELNRSTZcdelnrstz", "ČĎĚĽŇŘŠŤŽčďěľňřšťž"),
    ];
    let mut s = String::new();
    let mut accent = None;
    for &c in b {
        let accented = accent.take().and_then(|a| {
            let (_, from, to) = ACCENTS.iter().find(|(code, ..)| *code == a)?;
            to.chars().nth(from.find(c as char)?)
        });
        match c {
            _ if accented.is_some() => s.extend(accented),
            0x8A => s.push(' '),
            0x00..=0x1F | 0x7F..=0x9F | 0xFF => {}
            0xC0..=0xCF => accent = Some(c),
            0xA0.. => s.extend(HIGH.chars().nth(c as usize - 0xA0)),
            _ => s.push(c as char),
        }
    }
    s.trim().to_string()
}

/// One service from the SDT.
#[derive(Clone, Debug, Default)]
pub struct Service {
    pub id: u16,
    pub name: String,
    pub provider: String,
    /// service_type: 0x01 TV SD, 0x02 radio, 0x0C data, 0x16/0x19/0x1F TV HD/UHD, …
    pub kind: u8,
    /// free_CA_mode: at least one component is scrambled
    pub scrambled: bool,
    /// PMT PID from the PAT (0 = not in the PAT)
    pub pmt_pid: u16,
    /// elementary streams from the PMT (empty until it has been seen)
    pub streams: Vec<EsInfo>,
}

/// One elementary stream of a service, from its PMT.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EsInfo {
    pub pid: u16,
    /// stream_type: 0x02 MPEG-2 video, 0x03/0x04 MPEG audio (MP2), 0x0F AAC (ADTS),
    /// 0x11 AAC (LATM), 0x1B H.264, 0x24 HEVC, 0x06 private (AC-3/E-AC-3/subtitles/teletext,
    /// told apart by descriptors)
    pub stream_type: u8,
    /// ISO 639 language code (descriptor 0x0A), if given
    pub lang: String,
    /// for stream_type 0x06: AC-3 (descriptor 0x6A), E-AC-3 (0x7A), AAC (0x7C), teletext
    /// (0x56), subtitles (0x59)
    pub private_kind: u8,
}

impl EsInfo {
    pub fn kind_name(&self) -> &'static str {
        match (self.stream_type, self.private_kind) {
            (0x01 | 0x02, _) => "MPEG-2 video",
            (0x1B, _) => "H.264 video",
            (0x24, _) => "HEVC video",
            (0x03 | 0x04, _) => "MPEG audio (MP2)",
            (0x0F, _) | (0x06, 0x7C) => "AAC audio",
            (0x11, _) => "AAC audio (LATM)",
            (0x06, 0x6A) | (0x81, _) => "AC-3 audio",
            (0x06, 0x7A) => "E-AC-3 audio",
            (0x06, 0x56) => "teletext",
            (0x06, 0x59) => "subtitles",
            (0x05, _) | (0x0B, _) | (0x0C, _) | (0x0D, _) => "data",
            _ => "other",
        }
    }

    /// True for audio the receiver can play (see `catv::radio`): MPEG-1/2 Layer II and AAC
    /// in LATM, which is what the Ziggo radio services use.
    pub fn playable(&self) -> bool {
        matches!(self.stream_type, 0x03 | 0x04 | 0x11)
    }
}

impl Service {
    /// Digital radio: service_type 0x02, or 0x0A for the advanced codecs.
    pub fn is_radio(&self) -> bool {
        matches!(self.kind, 0x02 | 0x0A)
    }

    pub fn kind_name(&self) -> &'static str {
        match self.kind {
            0x01 | 0x11 => "TV",
            0x16 => "TV (SD AVC)",
            0x19 => "TV HD",
            0x1F => "TV UHD",
            0x02 | 0x0A => "radio",
            0x0C => "data",
            0x00 => "",
            _ => "other",
        }
    }
}

/// One multiplex from a cable delivery system descriptor in the NIT.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CableMux {
    pub ts_id: u16,
    /// Hz
    pub frequency: u64,
    /// 16 … 256 (0 = not given)
    pub qam: u32,
    /// symbols/s
    pub symbol_rate: u64,
    /// listed by the network this channel belongs to (NIT actual). The lists of other networks
    /// (NIT other: other operators, test regions) can give frequencies that are wrong here.
    pub own: bool,
}

/// Everything read from the stream so far (kept across captures of the same channel).
#[derive(Clone, Debug, Default)]
pub struct TsInfo {
    pub packets: u64,
    /// packets flagged as uncorrectable by the RS decoder
    pub errored: u64,
    /// continuity counter jumps on PIDs with payload (missing packets)
    pub cc_errors: u64,
    /// packets per PID
    pub pids: BTreeMap<u16, u64>,
    pub ts_id: Option<u16>,
    pub network_id: Option<u16>,
    pub network_name: String,
    pub services: BTreeMap<u16, Service>,
    /// services of the network's other multiplexes, from SDT other: (ts_id, service_id)
    pub other_services: BTreeMap<(u16, u16), Service>,
    pub muxes: Vec<CableMux>,
    /// multiplexes that the own network lists without a frequency (Ziggo: the regional ones)
    pub no_freq: BTreeSet<u16>,
    /// sections with a good / bad CRC
    pub sections_ok: u64,
    pub sections_bad: u64,
    /// sections seen per (PID, table_id): (CRC ok, CRC bad)
    pub tables: BTreeMap<(u16, u8), (u64, u64)>,
    /// UTC time from the TDT, if seen ("2026-12-11 15:44:54")
    pub utc: String,
}

impl TsInfo {
    /// True when this looks like a DOCSIS downstream (most packets on PID 0x1FFE).
    pub fn is_docsis(&self) -> bool {
        let d = self.pids.get(&PID_DOCSIS).copied().unwrap_or(0);
        self.packets > 50 && d * 2 > self.packets.saturating_sub(self.errored)
    }
}

/// Collects one PID's sections.
#[derive(Default)]
struct Assembler {
    buf: Vec<u8>,
    active: bool,
}

/// Parses TS packets into [`TsInfo`].
#[derive(Default)]
pub struct TsParser {
    pub info: TsInfo,
    asm: HashMap<u16, Assembler>,
    cc: HashMap<u16, u8>,
    /// SDT / NIT sections already parsed (table, extension, section number, version)
    seen: std::collections::HashSet<(u8, u16, u8, u8)>,
    /// PMT PIDs announced by the PAT
    pmt_pids: std::collections::HashSet<u16>,
}

impl TsParser {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, pkt: &[u8; 188]) {
        self.info.packets += 1;
        // Packets the RS decoder couldn't repair usually still have most bytes right. They
        // are left out of the statistics, but their payload still goes to the section
        // assemblers: every section carries a CRC-32, so a damaged one is simply rejected,
        // while an intact one (the damage was elsewhere in the packet) is kept. With a
        // marginal MER this is what gets the multi-packet SDT and NIT through.
        let errored = pkt[1] & 0x80 != 0;
        if errored {
            self.info.errored += 1;
        }
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | pkt[2] as u16;
        if !errored {
            *self.info.pids.entry(pid).or_default() += 1;
        }
        let pusi = pkt[1] & 0x40 != 0;
        let afc = (pkt[3] >> 4) & 3;
        let cc = pkt[3] & 0x0F;
        if afc & 1 != 0 && pid != PID_NULL && !errored {
            if let Some(&prev) = self.cc.get(&pid) {
                // the same counter twice is an allowed duplicate
                if cc != prev && cc != (prev + 1) & 0x0F {
                    self.info.cc_errors += 1;
                }
            }
            self.cc.insert(pid, cc);
        }
        // only the SI PIDs (and the services' PMTs) are assembled into sections
        let wanted = matches!(pid, PID_PAT | PID_NIT | PID_SDT | PID_TDT) || self.pmt_pids.contains(&pid);
        if !wanted || afc & 1 == 0 {
            return;
        }
        let mut p = 4;
        if afc & 2 != 0 {
            p += 1 + pkt[4] as usize;
        }
        if p >= 188 {
            return;
        }
        let payload = &pkt[p..];
        let a = self.asm.entry(pid).or_default();
        let mut done: Vec<Vec<u8>> = Vec::new();
        if pusi {
            let ptr = payload[0] as usize;
            if 1 + ptr > payload.len() {
                a.active = false;
                return;
            }
            // the bytes before the pointer finish the previous section
            if a.active {
                a.buf.extend_from_slice(&payload[1..1 + ptr]);
                take_sections(&mut a.buf, &mut done);
            }
            a.buf.clear();
            a.buf.extend_from_slice(&payload[1 + ptr..]);
            a.active = true;
            take_sections(&mut a.buf, &mut done);
        } else if a.active {
            a.buf.extend_from_slice(payload);
            take_sections(&mut a.buf, &mut done);
        }
        for s in done {
            self.section(pid, &s);
        }
    }

    fn section(&mut self, pid: u16, s: &[u8]) {
        let table = s[0];
        // TDT (0x70) has no CRC; everything else here has the long form with CRC-32
        if table == 0x70 {
            if pid == PID_TDT && s.len() >= 8 {
                self.info.utc = mjd_utc(&s[3..8]);
            }
            return;
        }
        let ok = s.len() >= 12 && crc32(s) == 0;
        let t = self.info.tables.entry((pid, table)).or_default();
        if ok { t.0 += 1 } else { t.1 += 1 }
        if !ok {
            self.info.sections_bad += 1;
            return;
        }
        self.info.sections_ok += 1;
        let ext = u16::from_be_bytes([s[3], s[4]]);
        let version = (s[5] >> 1) & 0x1F;
        let secno = s[6];
        let body = &s[8..s.len() - 4];
        match (pid, table) {
            (PID_PAT, 0x00) => {
                self.info.ts_id = Some(ext);
                for e in body.chunks_exact(4) {
                    let prog = u16::from_be_bytes([e[0], e[1]]);
                    let ppid = u16::from_be_bytes([e[2] & 0x1F, e[3]]);
                    if prog != 0 {
                        self.info.services.entry(prog).or_default().id = prog;
                        self.info.services.get_mut(&prog).unwrap().pmt_pid = ppid;
                        self.pmt_pids.insert(ppid);
                    }
                }
            }
            // PMT: the elementary streams of one program (ext = program_number)
            (_, 0x02) => {
                if body.len() < 4 {
                    return;
                }
                let pinfo = (((body[2] & 0x0F) as usize) << 8) | body[3] as usize;
                let mut rest = body.get(4 + pinfo..).unwrap_or(&[]);
                let mut streams = Vec::new();
                while rest.len() >= 5 {
                    let st = rest[0];
                    let epid = (((rest[1] & 0x1F) as u16) << 8) | rest[2] as u16;
                    let len = (((rest[3] & 0x0F) as usize) << 8) | rest[4] as usize;
                    let d = rest.get(5..5 + len).unwrap_or(&[]);
                    let mut es = EsInfo {
                        pid: epid,
                        stream_type: st,
                        ..Default::default()
                    };
                    for (tag, data) in descriptors(d) {
                        match tag {
                            0x0A if data.len() >= 3 => es.lang = String::from_utf8_lossy(&data[..3]).into_owned(),
                            0x6A | 0x7A | 0x7C | 0x56 | 0x59 if es.private_kind == 0 => es.private_kind = tag,
                            _ => {}
                        }
                    }
                    streams.push(es);
                    rest = rest.get(5 + len..).unwrap_or(&[]);
                }
                let svc = self.info.services.entry(ext).or_default();
                svc.id = ext;
                svc.pmt_pid = pid;
                svc.streams = streams;
            }
            // SDT actual (0x42): this multiplex; SDT other (0x46): the network's other
            // multiplexes (ext = their transport_stream_id)
            (PID_SDT, 0x42 | 0x46) => {
                if !self.seen.insert((table, ext, secno, version)) {
                    return;
                }
                let actual = table == 0x42;
                if actual {
                    self.info.ts_id = Some(ext);
                }
                if body.len() < 3 {
                    return;
                }
                if actual {
                    self.info.network_id = Some(u16::from_be_bytes([body[0], body[1]]));
                }
                let mut p = 3;
                while p + 5 <= body.len() {
                    let sid = u16::from_be_bytes([body[p], body[p + 1]]);
                    let free_ca = body[p + 3] & 0x10 != 0;
                    let dlen = (((body[p + 3] & 0x0F) as usize) << 8) | body[p + 4] as usize;
                    let d = &body[(p + 5).min(body.len())..(p + 5 + dlen).min(body.len())];
                    let svc = if actual {
                        self.info.services.entry(sid).or_default()
                    } else {
                        self.info.other_services.entry((ext, sid)).or_default()
                    };
                    svc.id = sid;
                    svc.scrambled = free_ca;
                    for (tag, data) in descriptors(d) {
                        // service_descriptor
                        if tag == 0x48 && data.len() >= 3 {
                            svc.kind = data[0];
                            let pl = data[1] as usize;
                            if 2 + pl < data.len() {
                                svc.provider = dvb_text(&data[2..2 + pl]);
                                let nl = data[2 + pl] as usize;
                                let ns = 3 + pl;
                                svc.name = dvb_text(&data[ns.min(data.len())..(ns + nl).min(data.len())]);
                            }
                        }
                    }
                    p += 5 + dlen;
                }
            }
            // NIT actual (0x40) and other (0x41): both list multiplexes
            (PID_NIT, 0x40 | 0x41) => {
                if !self.seen.insert((table, ext, secno, version)) {
                    return;
                }
                if table == 0x40 {
                    self.info.network_id = Some(ext);
                }
                if body.len() < 2 {
                    return;
                }
                let nlen = (((body[0] & 0x0F) as usize) << 8) | body[1] as usize;
                let nd = &body[2.min(body.len())..(2 + nlen).min(body.len())];
                for (tag, data) in descriptors(nd) {
                    if tag == 0x40 && table == 0x40 {
                        self.info.network_name = dvb_text(data);
                    }
                }
                let mut p = 2 + nlen;
                if p + 2 > body.len() {
                    return;
                }
                let loop_len = (((body[p] & 0x0F) as usize) << 8) | body[p + 1] as usize;
                p += 2;
                let end = (p + loop_len).min(body.len());
                while p + 6 <= end {
                    let tsid = u16::from_be_bytes([body[p], body[p + 1]]);
                    let dlen = (((body[p + 4] & 0x0F) as usize) << 8) | body[p + 5] as usize;
                    let d = &body[p + 6..(p + 6 + dlen).min(end)];
                    let own = table == 0x40;
                    let mut has_freq = false;
                    for (tag, data) in descriptors(d) {
                        // cable_delivery_system_descriptor
                        if tag == 0x44 && data.len() >= 11 {
                            let f = bcd(&data[0..4]); // XXXX.XXXX MHz → units of 100 Hz
                            let qam = match data[6] {
                                1 => 16,
                                2 => 32,
                                3 => 64,
                                4 => 128,
                                5 => 256,
                                _ => 0,
                            };
                            // symbol rate: 7 BCD digits XXX.XXXX Msym/s (units of 100 sym/s)
                            let srb = [data[7], data[8], data[9], data[10] & 0xF0];
                            let sr = bcd(&srb) / 10;
                            let mux = CableMux {
                                ts_id: tsid,
                                frequency: f * 100,
                                qam,
                                symbol_rate: sr * 100,
                                own,
                            };
                            has_freq |= mux.frequency > 0;
                            // the same entry can be in the lists of several networks
                            match self.info.muxes.iter_mut().find(|m| CableMux { own, ..(**m).clone() } == mux) {
                                Some(m) => m.own |= own,
                                None => self.info.muxes.push(mux),
                            }
                        }
                    }
                    if own && !has_freq {
                        self.info.no_freq.insert(tsid);
                    }
                    p += 6 + dlen;
                }
                self.info.muxes.sort_by_key(|m| m.frequency);
            }
            _ => {}
        }
    }
}

/// Moves every complete section at the front of `buf` into `out` (stops at 0xFF stuffing).
fn take_sections(buf: &mut Vec<u8>, out: &mut Vec<Vec<u8>>) {
    loop {
        if buf.len() < 3 || buf[0] == 0xFF {
            if !buf.is_empty() && buf[0] == 0xFF {
                buf.clear();
            }
            return;
        }
        let len = 3 + ((((buf[1] & 0x0F) as usize) << 8) | buf[2] as usize);
        if buf.len() < len {
            return;
        }
        out.push(buf[..len].to_vec());
        buf.drain(..len);
    }
}

/// (tag, data) for each descriptor in a descriptor loop.
fn descriptors(mut d: &[u8]) -> Vec<(u8, &[u8])> {
    let mut v = Vec::new();
    while d.len() >= 2 {
        let tag = d[0];
        let len = d[1] as usize;
        if 2 + len > d.len() {
            break;
        }
        v.push((tag, &d[2..2 + len]));
        d = &d[2 + len..];
    }
    v
}

/// BCD digits as a number (two digits per byte).
fn bcd(b: &[u8]) -> u64 {
    let mut v = 0u64;
    for &x in b {
        v = v * 100 + ((x >> 4) as u64) * 10 + (x & 0x0F) as u64;
    }
    v
}

/// 16-bit MJD + 6 BCD digits → "YYYY-MM-DD HH:MM:SS" (EN 300 468 Annex C).
fn mjd_utc(b: &[u8]) -> String {
    let mjd = u16::from_be_bytes([b[0], b[1]]) as f64;
    let yp = ((mjd - 15078.2) / 365.25).floor();
    let mp = ((mjd - 14956.1 - (yp * 365.25).floor()) / 30.6001).floor();
    let day = mjd - 14956.0 - (yp * 365.25).floor() - (mp * 30.6001).floor();
    let k = if mp == 14.0 || mp == 15.0 { 1.0 } else { 0.0 };
    let year = 1900.0 + yp + k;
    let month = mp - 1.0 - k * 12.0;
    let h = |x: u8| (x >> 4) * 10 + (x & 0x0F);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        year as i32,
        month as i32,
        day as i32,
        h(b[2]),
        h(b[3]),
        h(b[4])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crc_of_known_pat() {
        // a PAT section: ts_id 1, programme 1 → PMT PID 0x1000, with its CRC
        let mut s = vec![0x00, 0xB0, 0x0D, 0x00, 0x01, 0xC1, 0x00, 0x00, 0x00, 0x01, 0xF0, 0x00];
        let c = crc32(&s);
        s.extend_from_slice(&c.to_be_bytes());
        assert_eq!(crc32(&s), 0);
    }

    #[test]
    fn accents_of_the_default_table() {
        assert_eq!(dvb_text(b"Radio Exterior de Espa\xC4na"), "Radio Exterior de España");
        assert_eq!(dvb_text(b"Caf\xC2e \xC8Uber \xF9 \xA45 \xDF \xE0"), "Café Über ø €5 ⅞ Ω");
        // an accent on a letter it doesn't go with is dropped, the letter stays
        assert_eq!(dvb_text(b"a\xC4x"), "ax");
        // other tables are not touched: Latin-9 and UTF-8
        assert_eq!(dvb_text(b"\x0BEspa\xF1a"), "España");
        assert_eq!(dvb_text(b"\x15Espa\xC3\xB1a"), "España");
    }

    #[test]
    fn mjd() {
        // EN 300 468 example: 93/10/13 12:45:00 = MJD 0xC079
        assert_eq!(mjd_utc(&[0xC0, 0x79, 0x12, 0x45, 0x00]), "1993-10-13 12:45:00");
    }

    #[test]
    fn nit_keeps_the_networks_apart() {
        // one multiplex: ts_id, original network 1, and a cable delivery descriptor if `mhz` > 0
        let mux = |ts: u16, mhz: u32| {
            let mut m = [&ts.to_be_bytes()[..], &[0, 1]].concat();
            if mhz == 0 {
                m.extend([0xF0, 0]);
            } else {
                let b = |v: u32| ((v / 10 % 10) << 4 | v % 10) as u8;
                m.extend([0xF0, 13, 0x44, 11, b(mhz / 100), b(mhz), 0, 0, 0xFF, 0xF2, 5, 0x00, 0x69, 0x00, 0x0F]);
            }
            m
        };
        let mut p = TsParser::new();
        for (table, ext, list) in [
            (0x41, 9876u16, vec![mux(2112, 714), mux(2061, 298)]),
            (0x40, 1536, vec![mux(2112, 290), mux(2061, 298), mux(3184, 0)]),
        ] {
            let list = list.concat();
            let mut s = vec![table, 0xF0, (13 + list.len()) as u8];
            s.extend(ext.to_be_bytes());
            s.extend([0xC1, 0, 0, 0xF0, 0, 0xF0, list.len() as u8]);
            s.extend(list);
            let c = crc32(&s);
            s.extend(c.to_be_bytes());
            p.section(PID_NIT, &s);
        }
        let got: Vec<_> = p.info.muxes.iter().map(|m| (m.ts_id, m.frequency / 1_000_000, m.own)).collect();
        assert_eq!(got, [(2112, 290, true), (2061, 298, true), (2112, 714, false)]);
        assert_eq!(p.info.no_freq.iter().copied().collect::<Vec<_>>(), [3184]);
    }
}
