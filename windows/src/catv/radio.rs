//! Cable radio: pull one audio stream out of the transport stream and decode it to PCM.
//!
//! ```text
//! TS packets ─▶ PesAssembler (one PID) ─▶ PES payload + PTS ─▶ framer ─▶ decoder ─▶ PCM
//!                                                           MP2: MPEG-1/2 Layer II frames → symphonia
//!                                                           AAC: LOAS/LATM frames → faad2 (as for DAB+)
//! ```
//!
//! On the Ziggo feed (434 MHz) the Dutch stations are MPEG-1 Layer II ("MP2") and the German
//! public ones AAC in LATM (stream_type 0x11). The receiver can't keep up with the 20 MS/s
//! stream in real time, so the audio is decoded from a recording (see `cli::radio_cmd`). Packets
//! Reed-Solomon couldn't repair keep their place, with their bytes marked: a damaged stretch is
//! never decoded (it would chirp) but filled from the sound around it (`mp2`, `conceal`). Longer
//! gaps become silence, placed by the PES time stamps (PTS), so the timing stays right.

use super::ts::EsInfo;
use super::{conceal, mp2};

/// Output sample rate.
pub const OUT_RATE: u32 = 48_000;

/// Reassembles the PES packets of one PID. Packets that Reed-Solomon couldn't repair wait until
/// the next good one: its continuity counter tells how many there should have been.
pub struct PesAssembler {
    pid: u16,
    buf: Vec<u8>,
    /// for each byte of `buf`: it can't be trusted
    bad: Vec<bool>,
    active: bool,
    cc: Option<u8>,
    pending: Vec<[u8; 188]>,
    /// length of the optional PES header in the last good packet that started one
    hlen: Option<u8>,
    pub packets: u64,
    pub errored: u64,
    pub cc_gaps: u64,
}

/// One PES packet's payload.
pub struct Pes {
    /// presentation time stamp, 90 kHz units, if present
    pub pts: Option<u64>,
    pub data: Vec<u8>,
    /// for each byte of `data`: it came in a damaged packet, or stands in for a missing one
    pub bad: Vec<bool>,
}

/// More missing packets than this (about 0.1 s of radio) are left to the time stamps.
const MAX_FILL: usize = 16;

impl PesAssembler {
    pub fn new(pid: u16) -> Self {
        Self {
            pid,
            buf: Vec::new(),
            bad: Vec::new(),
            active: false,
            cc: None,
            pending: Vec::new(),
            hlen: None,
            packets: 0,
            errored: 0,
            cc_gaps: 0,
        }
    }

    /// Feeds one TS packet; `out` gets the PES packets that are now complete.
    pub fn push(&mut self, pkt: &[u8; 188], out: &mut Vec<Pes>) {
        let pid = (((pkt[1] & 0x1F) as u16) << 8) | pkt[2] as u16;
        if pid != self.pid {
            return;
        }
        self.packets += 1;
        if pkt[1] & 0x80 != 0 {
            self.errored += 1;
            if self.pending.len() < 4 * MAX_FILL {
                self.pending.push(*pkt);
            }
            return;
        }
        if pkt[3] & 0x10 == 0 {
            return; // no payload: the counter doesn't move
        }
        let cc = pkt[3] & 0x0F;
        let waiting = std::mem::take(&mut self.pending);
        if let Some(prev) = self.cc {
            if cc == prev && waiting.len() < 8 {
                return; // duplicate
            }
            // the counter only gives the number of missing packets modulo 16
            let mut missing = (cc.wrapping_sub(prev + 1) & 0x0F) as usize;
            while missing + 8 < waiting.len() {
                missing += 16;
            }
            if missing > waiting.len() {
                self.cc_gaps += 1;
            }
            if missing <= MAX_FILL {
                let mut w = waiting.iter().peekable();
                for k in 0..missing {
                    let want = (prev as usize + 1 + k) as u8 & 0x0F;
                    let fits = |p: Option<&&[u8; 188]>| p.is_some_and(|p| p[3] & 0x0F == want);
                    // damaged packets whose PID looked like ours by accident are left out
                    while w.len() > missing - k && !fits(w.peek()) {
                        w.next();
                    }
                    let take = w.len() >= missing - k || fits(w.peek());
                    match if take { w.next() } else { None } {
                        Some(p) => self.damaged(p, out),
                        None => self.add(&[0; 184], true),
                    }
                }
            } else {
                // too long to bridge: go on with the next PES packet
                self.finish(out);
                self.active = false;
            }
        }
        self.cc = Some(cc);
        let p = if pkt[3] & 0x20 != 0 { 5 + pkt[4] as usize } else { 4 };
        if p >= 188 {
            return;
        }
        if pkt[1] & 0x40 != 0 {
            self.finish(out);
            self.active = true;
            let b = &pkt[p..];
            if b.len() > 8 && b[..3] == [0, 0, 1] {
                self.hlen = Some(b[8]);
            }
        }
        self.add(&pkt[p..], false);
    }

    fn add(&mut self, b: &[u8], bad: bool) {
        if self.active {
            self.buf.extend_from_slice(b);
            self.bad.resize(self.buf.len(), bad);
        }
    }

    fn finish(&mut self, out: &mut Vec<Pes>) {
        if self.active {
            out.extend(parse_pes(&self.buf, &self.bad));
        }
        self.buf.clear();
        self.bad.clear();
    }

    /// Adds a damaged packet. Most of its bytes are right, so its headers are believed as far as
    /// they make sense.
    fn damaged(&mut self, pkt: &[u8; 188], out: &mut Vec<Pes>) {
        // an adaptation field in front of the payload is mostly stuffing
        let af = pkt[4] as usize;
        let stuffed = pkt[3] & 0x20 != 0
            && af < 183
            && (af < 8 || pkt[6..5 + af].iter().filter(|b| **b == 0xFF).count() * 2 > af);
        let mut b = pkt[if stuffed { 5 + af } else { 4 }..].to_vec();
        let start = [0, 0, 1, 0xC0].iter().zip(&b).filter(|(a, b)| *a == *b).count();
        if let Some(h) = self.hlen
            && pkt[1] & 0x40 != 0
            && start >= 3
            && b.len() > 9 + h as usize
        {
            self.finish(out);
            self.active = true;
            // a header without length and time stamp
            b[..9].copy_from_slice(&[0, 0, 1, 0xC0, 0, 0, 0x80, 0, h]);
        }
        self.add(&b, true);
    }
}

/// Splits a PES packet into header fields and payload.
fn parse_pes(b: &[u8], bad: &[bool]) -> Option<Pes> {
    if b.len() < 9 || b[0] != 0 || b[1] != 0 || b[2] != 1 {
        return None;
    }
    let hlen = b[8] as usize;
    if 9 + hlen > b.len() {
        return None;
    }
    let pts = if b[7] & 0x80 != 0 && hlen >= 5 {
        let t = &b[9..14];
        Some(
            (((t[0] >> 1) & 0x07) as u64) << 30
                | (t[1] as u64) << 22
                | ((t[2] >> 1) as u64) << 15
                | (t[3] as u64) << 7
                | (t[4] >> 1) as u64,
        )
    } else {
        None
    };
    // PES_packet_length (0 = unbounded) can cut off stuffing at the end
    let plen = u16::from_be_bytes([b[4], b[5]]) as usize;
    let end = if plen > 0 { (6 + plen).min(b.len()) } else { b.len() };
    let end = end.max(9 + hlen);
    Some(Pes {
        pts,
        data: b[9 + hlen..end].to_vec(),
        bad: bad[9 + hlen..end].to_vec(),
    })
}

// ------------------------------------------------------------------ decoders

/// Decoded audio: interleaved stereo frames at `rate`.
pub struct Pcm {
    pub rate: u32,
    pub frames: Vec<[f32; 2]>,
}

/// What a decoder makes of one PES payload.
#[derive(Default)]
struct Sound {
    frames: Vec<[f32; 2]>,
    /// stretches of `frames` to be filled in; they may reach into what follows
    holes: Vec<(usize, usize)>,
    /// where in `frames` the first audio frame that starts in this PES packet begins: the one its
    /// time stamp is for
    lead: usize,
}

trait Decoder {
    /// Decodes one PES payload, appends to `out` and returns the sample rate.
    fn decode(&mut self, pes: &Pes, out: &mut Sound) -> Option<u32>;
    fn counts(&self) -> Counts;
}

/// Audio frames so far.
#[derive(Clone, Copy, Default)]
pub struct Counts {
    pub ok: u64,
    /// damaged in part (MP2), and filled in
    pub patched: u64,
    /// lost, and filled in
    pub lost: u64,
}

/// MPEG-1/2 Layer II, frame by frame through symphonia.
struct Mp2 {
    dec: symphonia::default::codecs::MpaDecoder,
    pending: Vec<u8>,
    bad: Vec<bool>,
    /// header word of the stream, once known
    key: Option<u32>,
    /// the last frame ended where the next one is looked for
    in_step: bool,
    n: Counts,
    pcm: Vec<f32>,
}

/// Frames of sound in a Layer II frame, and what its filter bank adds to a hole: its output comes
/// some 240 frames late, spread over about 100 either way.
const MP2_FRAME: usize = 1152;
const MP2_DELAY: (usize, usize) = (140, 340);

/// More data is needed to tell.
struct More;

impl Mp2 {
    fn new() -> Option<Self> {
        use symphonia::core::codecs::audio::well_known::CODEC_ID_MP2;
        use symphonia::core::codecs::audio::{AudioCodecParameters, AudioDecoderOptions};
        let mut params = AudioCodecParameters::new();
        params.for_codec(CODEC_ID_MP2);
        let dec = symphonia::default::codecs::MpaDecoder::try_new(&params, &AudioDecoderOptions::default()).ok()?;
        Some(Self {
            dec,
            pending: Vec::new(),
            bad: Vec::new(),
            key: None,
            in_step: false,
            n: Counts::default(),
            pcm: Vec::new(),
        })
    }

    /// Length and header word of the frame at `i`, if one starts there.
    fn frame_at(&mut self, i: usize) -> Result<Option<(usize, u32)>, More> {
        let word = |at: usize| self.pending.get(at..at + 4).map(mp2::word).ok_or(More);
        let sound = |at: usize| !self.bad[at..at + 4].contains(&true);
        let w = word(i)?;
        let h = mp2::header(w);
        if let (Some(h), Some(key)) = (h, self.key)
            && mp2::same_stream(w, key)
        {
            return Ok(Some((h.len, w)));
        }
        // a new stream needs two headers in a row
        if let Some(h) = h
            && sound(i)
        {
            let next = word(i + h.len)?;
            if mp2::same_stream(next, w) && sound(i + h.len) {
                self.key = Some(w);
                return Ok(Some((h.len, w)));
            }
        }
        // a damaged header where one is due: the frame counts if the next header is in its place,
        // or is damaged too
        if let Some(key) = self.key
            && self.in_step
            && !sound(i)
        {
            let len = mp2::header(key).map_or(0, |h| h.len);
            let next = word(i + len)?;
            if mp2::same_stream(next, key) || !sound(i + len) {
                return Ok(Some((len, key)));
            }
        }
        Ok(None)
    }
}

impl Decoder for Mp2 {
    fn decode(&mut self, pes: &Pes, out: &mut Sound) -> Option<u32> {
        use symphonia::core::codecs::audio::AudioDecoder;
        use symphonia::core::packet::PacketRef;
        use symphonia::core::units::{Duration, Timestamp};
        let old = self.pending.len();
        self.pending.extend_from_slice(&pes.data);
        self.bad.extend_from_slice(&pes.bad);
        let mut rate = None;
        let mut i = 0;
        while let Ok(found) = self.frame_at(i) {
            let Some((len, w)) = found else {
                self.in_step = false;
                i += 1;
                continue;
            };
            if i + len > self.pending.len() {
                break;
            }
            let mut frame = self.pending[i..i + len].to_vec();
            let h = mp2::header(mp2::word(&frame));
            // the damaged granules, or None if the frame is lost
            let mut mask = h.filter(|h| h.len == len).and_then(|h| mp2::quieten(&mut frame, &self.bad[i..i + len], &h));
            let carried = i < old;
            i += len;
            self.in_step = true;
            rate = mp2::header(w).map(|h| h.rate);
            let start = out.frames.len();
            for retry in [false, true] {
                if mask.is_none() {
                    // silence instead: it keeps the timing and lets the filter bank run on
                    frame = mp2::silent(w, len);
                }
                match self.dec.decode_ref(&PacketRef::new(0, Timestamp::ZERO, Duration::ZERO, &frame)) {
                    Ok(buf) => {
                        let ch = buf.spec().channels().count().max(1);
                        self.pcm.clear();
                        buf.copy_to_vec_interleaved(&mut self.pcm);
                        out.frames.extend(self.pcm.chunks_exact(ch).map(|f| [f[0], f[ch.min(2) - 1]]));
                        break;
                    }
                    Err(_) if !retry => mask = None,
                    Err(_) => self.dec.reset(),
                }
            }
            out.frames.resize(start + MP2_FRAME, [0.0; 2]);
            match mask {
                Some(0) => self.n.ok += 1,
                Some(m) => {
                    self.n.patched += 1;
                    for g in (0..12).filter(|g| m >> g & 1 == 1) {
                        out.holes.push((start + g * 96 + MP2_DELAY.0, start + (g + 1) * 96 + MP2_DELAY.1));
                    }
                }
                None => {
                    self.n.lost += 1;
                    out.holes.push((start + MP2_DELAY.0, start + MP2_FRAME + MP2_DELAY.1));
                }
            }
            if carried {
                out.lead = out.frames.len();
            }
        }
        self.pending.drain(..i);
        self.bad.drain(..i);
        rate
    }
    fn counts(&self) -> Counts {
        self.n
    }
}

// --- AAC in LOAS/LATM through faad2 (linked for DAB+ already)

#[repr(C)]
struct FrameInfo {
    bytesconsumed: std::os::raw::c_ulong,
    samples: std::os::raw::c_ulong,
    channels: u8,
    error: u8,
    samplerate: std::os::raw::c_ulong,
    sbr: u8,
    object_type: u8,
    header_type: u8,
    num_front_channels: u8,
    num_side_channels: u8,
    num_back_channels: u8,
    num_lfe_channels: u8,
    channel_position: [u8; 64],
    ps: u8,
}

#[cfg(feature = "dab")]
unsafe extern "C" {
    fn NeAACDecOpen() -> *mut std::ffi::c_void;
    fn NeAACDecInit2(
        h: *mut std::ffi::c_void,
        asc: *mut u8,
        size: std::os::raw::c_ulong,
        samplerate: *mut std::os::raw::c_ulong,
        channels: *mut u8,
    ) -> std::os::raw::c_char;
    fn NeAACDecDecode(h: *mut std::ffi::c_void, info: *mut FrameInfo, buf: *mut u8, size: std::os::raw::c_ulong) -> *mut std::ffi::c_void;
    fn NeAACDecClose(h: *mut std::ffi::c_void);
}

/// faad2 comes with the `dab` feature. Without it AAC stays silent: the decoder never starts.
#[cfg(not(feature = "dab"))]
#[allow(non_snake_case)]
mod no_faad {
    use super::FrameInfo;
    use std::{ffi::c_void, os::raw::c_ulong, ptr::null_mut};
    pub unsafe fn NeAACDecOpen() -> *mut c_void {
        null_mut()
    }
    pub unsafe fn NeAACDecInit2(_: *mut c_void, _: *mut u8, _: c_ulong, _: *mut c_ulong, _: *mut u8) -> i8 {
        -1
    }
    pub unsafe fn NeAACDecDecode(_: *mut c_void, _: *mut FrameInfo, _: *mut u8, _: c_ulong) -> *mut c_void {
        null_mut()
    }
    pub unsafe fn NeAACDecClose(_: *mut c_void) {}
}
#[cfg(not(feature = "dab"))]
use no_faad::*;

/// MSB-first bit reader.
struct Bits<'a> {
    b: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    fn get(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u32;
        for _ in 0..n {
            let byte = *self.b.get(self.pos / 8)?;
            v = (v << 1) | ((byte >> (7 - self.pos % 8)) & 1) as u32;
            self.pos += 1;
        }
        Some(v)
    }
    fn left(&self) -> usize {
        (self.b.len() * 8).saturating_sub(self.pos)
    }
}

/// LatmGetValue(): a variable-length number.
fn latm_value(r: &mut Bits) -> Option<u32> {
    let n = r.get(2)? + 1;
    let mut v = 0;
    for _ in 0..n {
        v = (v << 8) | r.get(8)?;
    }
    Some(v)
}

/// Reads an AudioSpecificConfig and returns it as whole bytes (faad2 wants it that way).
/// Handles the plain (AAC-LC) and explicitly signalled HE-AAC (object type 5 / 29) forms
/// DVB uses.
fn read_asc(r: &mut Bits) -> Option<Vec<u8>> {
    let start = r.pos;
    let aot = |r: &mut Bits| -> Option<u32> {
        let a = r.get(5)?;
        Some(if a == 31 { 32 + r.get(6)? } else { a })
    };
    let sfi = |r: &mut Bits| -> Option<()> {
        if r.get(4)? == 15 {
            r.get(24)?;
        }
        Some(())
    };
    let mut ot = aot(r)?;
    sfi(r)?;
    let chan = r.get(4)?;
    if ot == 5 || ot == 29 {
        sfi(r)?;
        ot = aot(r)?;
    }
    if matches!(ot, 1 | 2 | 3 | 4 | 6 | 7) {
        // GASpecificConfig
        r.get(1)?; // frameLengthFlag
        if r.get(1)? == 1 {
            r.get(14)?; // coreCoderDelay
        }
        let ext = r.get(1)?;
        if chan == 0 {
            return None; // program_config_element: not used on DVB
        }
        if ext == 1 && (ot == 6 || ot == 20) {
            r.get(3)?;
        }
    } else {
        return None;
    }
    // copy the bits start..pos into bytes
    let nbits = r.pos - start;
    let mut c = Bits { b: r.b, pos: start };
    let mut out = Vec::with_capacity(nbits.div_ceil(8));
    let mut left = nbits;
    while left > 0 {
        let n = left.min(8) as u32;
        out.push((c.get(n)? << (8 - n)) as u8);
        left -= n as usize;
    }
    Some(out)
}

struct Latm {
    h: *mut std::ffi::c_void,
    asc: Vec<u8>,
    ready: bool,
    rate: u32,
    pending: Vec<u8>,
    bad: Vec<bool>,
    n: Counts,
    /// frames of sound in the last AAC frame, and its bytes with the LOAS header
    frame: usize,
    bytes: usize,
    /// bytes skipped since the last frame
    skipped: usize,
    /// bytes of one AudioMuxElement's payload, reused
    payload: Vec<u8>,
}

// the faad2 handle is only used from the thread that owns the decoder
unsafe impl Send for Latm {}

impl Latm {
    fn new() -> Self {
        Self {
            h: unsafe { NeAACDecOpen() },
            asc: Vec::new(),
            ready: false,
            rate: 0,
            pending: Vec::new(),
            bad: Vec::new(),
            n: Counts::default(),
            frame: 0,
            bytes: 0,
            skipped: 0,
            payload: Vec::new(),
        }
    }

    /// Parses one AudioMuxElement (muxConfigPresent = 1) into `self.payload`; updates the
    /// AudioSpecificConfig when the element carries a new one.
    fn mux_element(&mut self, b: &[u8]) -> Option<()> {
        let mut r = Bits { b, pos: 0 };
        let same = r.get(1)?;
        if same == 0 {
            // StreamMuxConfig
            let version = r.get(1)?;
            let version_a = if version == 1 { r.get(1)? } else { 0 };
            if version_a != 0 {
                return None;
            }
            if version == 1 {
                latm_value(&mut r)?; // taraBufferFullness
            }
            r.get(1)?; // allStreamsSameTimeFraming
            r.get(6)?; // numSubFrames
            if r.get(4)? != 0 || r.get(3)? != 0 {
                return None; // more than one program / layer
            }
            let asc = if version == 0 {
                read_asc(&mut r)?
            } else {
                let len = latm_value(&mut r)? as usize;
                let p0 = r.pos;
                let a = read_asc(&mut r)?;
                r.pos = p0 + len; // skip any fill
                a
            };
            if r.get(3)? != 0 {
                return None; // frameLengthType other than 0
            }
            r.get(8)?; // latmBufferFullness
            if r.get(1)? == 1 {
                // otherDataPresent
                if version == 1 {
                    latm_value(&mut r)?;
                } else {
                    loop {
                        let esc = r.get(1)?;
                        r.get(8)?;
                        if esc == 0 {
                            break;
                        }
                    }
                }
            }
            if r.get(1)? == 1 {
                r.get(8)?; // crcCheckSum
            }
            if asc != self.asc {
                self.asc = asc;
                self.ready = false;
            }
        }
        if self.asc.is_empty() {
            return None;
        }
        // PayloadLengthInfo (frameLengthType 0)
        let mut len = 0usize;
        loop {
            let t = r.get(8)? as usize;
            len += t;
            if t != 255 {
                break;
            }
        }
        if len * 8 > r.left() {
            return None;
        }
        self.payload.clear();
        for _ in 0..len {
            self.payload.push(r.get(8)? as u8);
        }
        Some(())
    }
}

impl Latm {
    /// Frames of sound in an AAC frame: 1024, or 2048 with SBR.
    fn frame_len(&self, info: &FrameInfo) -> usize {
        if info.sbr != 0 || self.rate >= 44_100 && self.asc.first().map(|a| a >> 3) == Some(5) { 2048 } else { 1024 }
    }

    /// `n` lost frames: silence to keep the timing, to be filled in. The next good frame overlaps
    /// with the lost one, so most of it is spoilt too (three quarters did best).
    fn lose(&mut self, n: usize, out: &mut Sound) {
        self.n.lost += n as u64;
        let start = out.frames.len();
        out.frames.resize(start + n * self.frame, [0.0; 2]);
        if n * self.frame > 0 {
            out.holes.push((start, out.frames.len() + self.frame * 3 / 4));
        }
    }

    /// The length of the element whose LOAS header is at `i`, if there is one. After damage the
    /// next header must be in its place too.
    fn element_at(&self, i: usize) -> Result<Option<usize>, More> {
        let p = self.pending.get(i..i + 3).ok_or(More)?;
        if p[0] != 0x56 || p[1] & 0xE0 != 0xE0 {
            return Ok(None);
        }
        let len = (((p[1] & 0x1F) as usize) << 8) | p[2] as usize;
        if self.bad[i..i + 3].contains(&true) || self.skipped > 0 {
            let q = self.pending.get(i + 3 + len..i + 5 + len).ok_or(More)?;
            if q[0] != 0x56 || q[1] & 0xE0 != 0xE0 {
                return Ok(None);
            }
        }
        Ok(Some(len))
    }
}

impl Drop for Latm {
    fn drop(&mut self) {
        unsafe { NeAACDecClose(self.h) };
    }
}

impl Decoder for Latm {
    fn decode(&mut self, pes: &Pes, out: &mut Sound) -> Option<u32> {
        let old = self.pending.len();
        self.pending.extend_from_slice(&pes.data);
        self.bad.extend_from_slice(&pes.bad);
        let mut i = 0;
        let mut rate = None;
        // LOAS AudioSyncStream: 0x2B7 (11 bits), audioMuxLengthBytes (13 bits), element
        while let Ok(found) = self.element_at(i) {
            if i <= old {
                out.lead = out.frames.len();
            }
            let Some(len) = found else {
                self.skipped += 1;
                i += 1;
                continue;
            };
            if i + 3 + len > self.pending.len() {
                break;
            }
            // the frames that were in the skipped bytes, as far as can be told
            if self.skipped > 0 && self.bytes > 0 {
                let n = (self.skipped as f32 / self.bytes as f32).round() as usize;
                self.lose(n.min(8), out);
            }
            self.skipped = 0;
            if self.bad[i..i + 3 + len].contains(&true) {
                i += 3 + len;
                self.lose(1, out);
                continue;
            }
            let elem = self.pending[i + 3..i + 3 + len].to_vec();
            i += 3 + len;
            self.bytes = 3 + len;
            if self.mux_element(&elem).is_none() {
                if std::env::var_os("CATV_DIAG").is_some() && self.n.lost < 3 {
                    let hex: Vec<String> = elem.iter().take(24).map(|b| format!("{b:02X}")).collect();
                    println!("diag: LATM element rejected ({} bytes): {}", elem.len(), hex.join(" "));
                }
                self.lose(1, out);
                continue;
            }
            if !self.ready {
                let (mut sr, mut ch) = (0 as std::os::raw::c_ulong, 0u8);
                let mut asc = self.asc.clone();
                let r = unsafe { NeAACDecInit2(self.h, asc.as_mut_ptr(), asc.len() as _, &mut sr, &mut ch) };
                if std::env::var_os("CATV_DIAG").is_some() {
                    println!("diag: faad init {r}, ASC {:02X?}, {sr} Hz, {ch} ch", self.asc);
                }
                if r < 0 {
                    self.lose(1, out);
                    continue;
                }
                self.ready = true;
                self.rate = sr as u32;
            }
            let mut info: FrameInfo = unsafe { std::mem::zeroed() };
            let pcm = unsafe { NeAACDecDecode(self.h, &mut info, self.payload.as_mut_ptr(), self.payload.len() as _) };
            if info.error == 0 && info.samples == 0 {
                // faad2 holds back the first frame after (re)initialising: no output yet
                let n = if self.frame > 0 { self.frame } else { self.frame_len(&info) };
                out.frames.resize(out.frames.len() + n, [0.0; 2]);
                continue;
            }
            if info.error != 0 || pcm.is_null() {
                if std::env::var_os("CATV_DIAG").is_some() && self.n.lost < 5 {
                    println!(
                        "diag: faad error {} ({} payload bytes, first {:02X?})",
                        info.error,
                        self.payload.len(),
                        &self.payload[..self.payload.len().min(8)]
                    );
                }
                // a damaged frame can leave faad2 with a wrong idea of the channel layout
                // (every later frame then fails with "unexpected channel configuration
                // change"), so start a fresh decoder
                if info.error == 21 {
                    unsafe {
                        NeAACDecClose(self.h);
                        self.h = NeAACDecOpen();
                    }
                    self.ready = false;
                }
                self.frame = self.frame_len(&info);
                self.lose(1, out);
                continue;
            }
            let ch = info.channels.max(1) as usize;
            let s = unsafe { std::slice::from_raw_parts(pcm as *const i16, info.samples as usize) };
            for f in s.chunks_exact(ch) {
                let l = f[0] as f32 / 32768.0;
                let r = if ch > 1 { f[1] as f32 / 32768.0 } else { l };
                out.frames.push([l, r]);
            }
            self.frame = s.len() / ch;
            self.n.ok += 1;
            self.rate = info.samplerate as u32;
            rate = Some(self.rate);
        }
        self.pending.drain(..i);
        self.bad.drain(..i);
        rate
    }
    fn counts(&self) -> Counts {
        self.n
    }
}

// ------------------------------------------------------------------ the whole chain

/// Decodes the audio stream `es` from a run of TS packets.
pub struct RadioDecoder {
    pes: PesAssembler,
    dec: Box<dyn Decoder>,
    /// output at the source rate, with silence filled in for gaps by PTS; from `sent` on it is
    /// still to be handed out, and the part before that is kept for filling holes
    out: Vec<[f32; 2]>,
    sent: usize,
    /// stretches of `out` still to be filled in, in order
    holes: Vec<(usize, usize)>,
    gaps: Vec<(usize, usize)>,
    rate: u32,
    /// a time stamp and the position (counted from the first frame) it belongs to
    clock: Option<(u64, usize)>,
    /// frames dropped from the start of `out`, so positions stay comparable
    taken: usize,
    /// frames of silence put in for sound that never came
    absent: u64,
    pub pes_count: u64,
    pub pes_damaged: u64,
    tmp: Sound,
    done: Vec<Pes>,
}

/// Holes closer together than this are filled as one: the sound between them is too short to go by.
const JOIN: usize = 192;

impl RadioDecoder {
    pub fn new(es: &EsInfo) -> Option<Self> {
        let dec: Box<dyn Decoder> = match (es.stream_type, es.private_kind) {
            (0x03 | 0x04, _) => Box::new(Mp2::new()?),
            (0x11, _) => Box::new(Latm::new()),
            _ => return None,
        };
        Some(Self {
            pes: PesAssembler::new(es.pid),
            dec,
            out: Vec::new(),
            sent: 0,
            holes: Vec::new(),
            gaps: Vec::new(),
            rate: 0,
            clock: None,
            taken: 0,
            absent: 0,
            pes_count: 0,
            pes_damaged: 0,
            tmp: Sound::default(),
            done: Vec::new(),
        })
    }

    pub fn push(&mut self, pkt: &[u8; 188]) {
        let mut done = std::mem::take(&mut self.done);
        self.pes.push(pkt, &mut done);
        for pes in done.drain(..) {
            self.pes_in(&pes);
        }
        self.done = done;
    }

    fn pes_in(&mut self, pes: &Pes) {
        self.pes_count += 1;
        if pes.bad.contains(&true) {
            self.pes_damaged += 1;
        }
        self.tmp.frames.clear();
        self.tmp.holes.clear();
        self.tmp.lead = 0;
        let r = self.dec.decode(pes, &mut self.tmp);
        if let Some(r) = r {
            self.rate = r;
        }
        if self.rate == 0 {
            return;
        }
        let start = self.out.len();
        self.out.extend_from_slice(&self.tmp.frames[..self.tmp.lead]);
        // place by PTS: lost PES packets leave a gap, damaged headers can also give a frame too many
        if let Some(pts) = pes.pts {
            let now = self.taken + self.out.len();
            let (p0, n0) = *self.clock.get_or_insert((pts, now));
            // 33 bits, as a signed difference
            let ticks = ((pts.wrapping_sub(p0) << 31) as i64 >> 31) as f64;
            let off = n0 as i64 + (ticks * self.rate as f64 / 90_000.0) as i64 - now as i64;
            // small jitter is ignored; far off means that the station's clock has jumped
            if off.unsigned_abs() > 2 * self.rate as u64 {
                self.clock = Some((pts, now));
            } else if off > 256 {
                self.absent += off as u64;
                self.out.resize(self.out.len() + off as usize, [0.0; 2]);
                self.gaps.push((self.out.len() - off as usize, self.out.len()));
            } else if off < -256 {
                let at = self.out.len().saturating_sub(-off as usize).max(self.sent);
                self.out.truncate(at);
                self.gaps.push((at.saturating_sub(JOIN), at + JOIN));
            }
        }
        // positions after `lead` have moved with the correction
        let moved = self.out.len();
        self.out.extend_from_slice(&self.tmp.frames[self.tmp.lead..]);
        for (a, b) in std::mem::take(&mut self.tmp.holes) {
            let place = |p: usize| if p < self.tmp.lead { (start + p).min(moved) } else { moved + p - self.tmp.lead };
            self.gaps.push((place(a), place(b)));
        }
        self.gaps.sort_unstable();
        for (a, b) in std::mem::take(&mut self.gaps) {
            self.hole(a, b);
        }
    }

    fn hole(&mut self, a: usize, b: usize) {
        match self.holes.last_mut() {
            Some(h) if a <= h.1 + JOIN => *h = (h.0.min(a), h.1.max(b)),
            _ => self.holes.push((a, b)),
        }
    }

    /// Audio frames so far; those that never came are counted as lost.
    pub fn counts(&self) -> Counts {
        let mut n = self.dec.counts();
        n.lost += self.absent.div_ceil(MP2_FRAME as u64);
        n
    }

    /// Audio frames, TS packets / errored / continuity gaps on the PID.
    pub fn stats(&self) -> String {
        let n = self.counts();
        format!(
            "{} audio frames ok, {} partly and {} wholly filled in; {} PES ({} damaged); {} TS packets ({} errored, {} CC gaps)",
            n.ok, n.patched, n.lost, self.pes_count, self.pes_damaged, self.pes.packets, self.pes.errored, self.pes.cc_gaps
        )
    }

    /// The decoded audio with its holes filled, resampled to [`OUT_RATE`]. What a hole still needs
    /// from the sound to come is held back (about 50 ms) unless this is the `last` call.
    pub fn take_pcm(&mut self, last: bool) -> Pcm {
        let ready = if last { self.out.len() } else { self.out.len().saturating_sub(conceal::CONTEXT + JOIN) };
        let full = self.holes.iter().take_while(|h| last || h.1 <= ready).count();
        for (a, b) in self.holes.drain(..full) {
            conceal::fill(&mut self.out, a, b);
        }
        // the blend into a hole starts a little before it
        let upto = self.holes.first().map_or(ready, |h| ready.min(h.0.saturating_sub(JOIN))).max(self.sent);
        let frames = self.out[self.sent..upto].to_vec();
        let drop = upto.saturating_sub(conceal::CONTEXT + JOIN);
        self.out.drain(..drop);
        self.sent = upto - drop;
        self.taken += drop;
        for h in &mut self.holes {
            *h = (h.0 - drop, h.1 - drop);
        }
        if self.rate == 0 || self.rate == OUT_RATE {
            return Pcm { rate: OUT_RATE, frames };
        }
        // linear interpolation is fine for listening tests
        let step = self.rate as f64 / OUT_RATE as f64;
        let n = (frames.len() as f64 / step) as usize;
        let mut out = Vec::with_capacity(n);
        for k in 0..n {
            let t = k as f64 * step;
            let i = t as usize;
            let f = (t - i as f64) as f32;
            let a = frames[i];
            let b = *frames.get(i + 1).unwrap_or(&a);
            out.push([a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f]);
        }
        Pcm { rate: OUT_RATE, frames: out }
    }
}

/// Writes 16-bit stereo PCM as a WAV file.
pub fn write_wav(path: &str, pcm: &Pcm) -> std::io::Result<()> {
    let mut b = Vec::with_capacity(44 + pcm.frames.len() * 4);
    let data_len = (pcm.frames.len() * 4) as u32;
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&pcm.rate.to_le_bytes());
    b.extend_from_slice(&(pcm.rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for f in &pcm.frames {
        for s in f {
            b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
        }
    }
    std::fs::write(path, b)
}

/// Joins the packet runs of overlapping captures: finds where the start of `next` lies in the
/// end of `all` (by matching intact, non-null packets) and merges the overlap, keeping an
/// intact packet over an errored one. Without a match `next` is appended as it is (a gap in
/// the stream). Returns whether it matched.
pub fn stitch(all: &mut Vec<[u8; 188]>, next: Vec<[u8; 188]>) -> bool {
    let intact = |p: &[u8; 188]| p[1] & 0x80 == 0;
    let good = |p: &[u8; 188]| intact(p) && ((((p[1] & 0x1F) as u16) << 8) | p[2] as u16) != 0x1FFF;
    // the first intact packets of `next` that aren't null packets
    let probes: Vec<usize> = (0..next.len()).filter(|&i| good(&next[i])).take(48).collect();
    let tail = all.len().saturating_sub(20_000);
    // any of them can be the one that shows where `next` belongs: with a weak signal the same
    // packet is often errored in `all`
    for &a in probes.iter().take(16) {
        for j in (tail.max(a)..all.len()).rev() {
            if all[j] != next[a] {
                continue;
            }
            let base = j - a; // next[0] ↔ all[base]
            // compare where both copies are intact: they must agree (but for a rare false repair)
            let (mut agree, mut differ) = (0, 0);
            for &i in &probes {
                if base + i >= all.len() || !intact(&all[base + i]) {
                    continue;
                }
                if all[base + i] == next[i] { agree += 1 } else { differ += 1 }
            }
            if agree < 4 || differ * 8 > agree {
                continue;
            }
            for (k, p) in next.into_iter().enumerate() {
                let at = base + k;
                if at < all.len() {
                    if intact(&p) || !intact(&all[at]) {
                        all[at] = p;
                    }
                } else {
                    all.push(p);
                }
            }
            return true;
        }
    }
    all.extend(next);
    false
}

// ------------------------------------------------------------------ recording → transport stream

/// Piece length and step for [`decode_recording`]: 0.5 s pieces that overlap by 0.1 s, so
/// every packet lies wholly inside at least one piece (the receiver needs a few thousand
/// symbols to settle at the start of each piece).
const PIECE: usize = RATE as usize / 2;
const HOP: usize = RATE as usize * 2 / 5;

use super::{RATE, fec};
use crate::dsp::C32;

/// What [`decode_recording`] found.
pub struct Decoded {
    pub packets: Vec<[u8; 188]>,
    /// TS packets RS couldn't repair / all, over the pieces
    pub failed: u64,
    pub total: u64,
    /// mean MER of the pieces, dB
    pub mer_db: f32,
    /// pieces that wouldn't join their neighbour (a short gap in the stream)
    pub breaks: u32,
}

/// Demodulates a contiguous recording (int8 I/Q pairs, as the HackRF delivers them) in
/// overlapping pieces on `threads` threads and joins the pieces' transport streams.
/// `mapping` carries the FEC mapping from one call to the next (it is found on the first
/// piece and then reused).
pub fn decode_recording(
    raw: &[u8],
    freq: u64,
    mapping: &mut Option<(u32, fec::Mapping)>,
    threads: usize,
    passes: Option<usize>,
) -> Decoded {
    let total = raw.len() / 2;
    let mut starts = Vec::new();
    let mut s = 0;
    while s + PIECE / 2 < total || s == 0 {
        starts.push(s);
        s += HOP;
        if s >= total {
            break;
        }
    }
    let rs = fec::Rs::new();
    let piece = |start: usize, map: &mut Option<(u32, fec::Mapping)>| {
        let end = (start + PIECE).min(total);
        let x: Vec<C32> = raw[start * 2..end * 2]
            .chunks_exact(2)
            .map(|c| C32::new(c[0] as i8 as f32 / 128.0, c[1] as i8 as f32 / 128.0))
            .collect();
        super::analyse_packets(&x, RATE as f64, freq, &rs, map, passes)
    };
    let mut results: Vec<Option<(super::ChannelReport, Vec<[u8; 188]>)>> = (0..starts.len()).map(|_| None).collect();
    // while the mapping isn't known, pieces one at a time until one finds it (the search
    // needs a run of clean codewords, which a piece doesn't always have); the rest then
    // reuse it in parallel
    let mut first = 0;
    while mapping.is_none() && first < starts.len() {
        results[first] = Some(piece(starts[first], mapping));
        first += 1;
    }
    let shared = *mapping;
    let next = std::sync::atomic::AtomicUsize::new(first);
    let slots: Vec<Mutex<Option<(super::ChannelReport, Vec<[u8; 188]>)>>> = (0..starts.len()).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|sc| {
        for _ in 0..threads.max(1).min(starts.len()) {
            sc.spawn(|| {
                super::qam::single_threaded();
                let mut map = shared;
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if i >= starts.len() {
                        break;
                    }
                    *slots[i].lock() = Some(piece(starts[i], &mut map));
                }
            });
        }
    });
    for (i, s) in slots.into_iter().enumerate() {
        if let Some(r) = s.into_inner() {
            results[i] = Some(r);
        }
    }
    let mut out = Decoded {
        packets: Vec::new(),
        failed: 0,
        total: 0,
        mer_db: 0.0,
        breaks: 0,
    };
    let mut n = 0;
    for (rep, pk) in results.into_iter().flatten() {
        if std::env::var_os("CATV_DIAG").is_some() {
            println!("diag: piece MER {:.1}, {} packets, {} failed: {}", rep.mer_db, pk.len(), rep.fec.failed, rep.notes.join("; "));
        }
        out.failed += rep.fec.failed as u64;
        out.total += rep.fec.packets as u64;
        out.mer_db += rep.mer_db;
        n += 1;
        if pk.is_empty() {
            out.breaks += 1;
            continue;
        }
        if out.packets.is_empty() {
            out.packets = pk;
        } else if !stitch(&mut out.packets, pk) {
            out.breaks += 1;
        }
    }
    if n > 0 {
        out.mer_db /= n as f32;
    }
    out
}

/// Threads to decode with: all cores but a few for the UI, the USB driver and the engine.
pub fn decode_threads() -> usize {
    if let Some(n) = std::env::var("CATV_THREADS").ok().and_then(|v| v.parse().ok()) {
        return n;
    }
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).saturating_sub(3).clamp(1, 16)
}

// ------------------------------------------------------------------ live player

use crate::audio::AudioShared;
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Seconds of radio recorded per chunk. Each chunk is decoded while the next one records,
/// so this and the decoding time are most of the delay before the sound starts.
/// 3.6 s gives 9 pieces of 0.5 s, each decoded on a thread of its own; on an i9-12900T that takes
/// about a quarter of the time the chunk lasts.
pub const CHUNK_SECS: f64 = 3.6;
/// How long the first sound is held back, s: the next chunk may take that much longer to decode
/// before there is a gap.
const MARGIN_SECS: f32 = 1.0;
/// About how long after the click the sound starts, s (for the panel).
pub const DELAY_SECS: u32 = 6;
/// Data-aided passes per piece in the live player (see `analyse_packets`).
const LIVE_PASSES: usize = 4;
/// Overlap carried from one chunk into the next, so the packets at the boundary decode.
const CARRY: usize = RATE as usize / 8;

/// Radio state for the panel.
#[derive(Clone, Debug, Default)]
pub struct RadioStatus {
    pub freq: u64,
    pub sid: u16,
    pub name: String,
    /// "Recording the first 3 s…", "Playing", "Decoder can't keep up…"
    pub state: String,
    pub detail: String,
    /// decoded audio waiting to be played, s
    pub buffered_s: f32,
    /// decode time per chunk / chunk length (below 1 keeps up)
    pub load: f32,
    /// share of audio frames damaged and filled in, last chunk
    pub loss: f32,
}

/// Feeds a recording, chunk by chunk, through the decoder to the audio output. Owned by the
/// CATV controller; dropping it stops everything.
pub struct RadioPlayer {
    pub freq: u64,
    tx: Option<Sender<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    /// int8 I/Q being recorded for the next chunk
    rec: Vec<u8>,
    /// chunks dropped because the decoder was still busy
    pub dropped: u32,
}

impl RadioPlayer {
    pub fn start(freq: u64, sid: u16, name: String, audio: Arc<AudioShared>, status: Arc<Mutex<crate::engine::Status>>) -> Self {
        let (tx, rx) = bounded::<Vec<u8>>(1);
        let stop = Arc::new(AtomicBool::new(false));
        let pcm: Arc<Mutex<VecDeque<[f32; 2]>>> = Arc::new(Mutex::new(VecDeque::new()));
        {
            // decoder thread: chunk → TS → audio frames
            let (stop, pcm, status) = (stop.clone(), pcm.clone(), status.clone());
            std::thread::Builder::new()
                .name("catv-radio".into())
                .spawn(move || decode_loop(rx, freq, sid, name, pcm, status, stop))
                .expect("radio thread");
        }
        {
            // feeder: hands the decoded audio to the output at the pace it plays
            let (stop, pcm) = (stop.clone(), pcm.clone());
            std::thread::Builder::new()
                .name("catv-audio".into())
                .spawn(move || feed_loop(audio, pcm, stop))
                .expect("feeder thread");
        }
        Self {
            freq,
            tx: Some(tx),
            stop,
            rec: Vec::new(),
            dropped: 0,
        }
    }

    /// Adds one block of samples (already tuned to `freq`). `gap`: blocks were lost before
    /// this one. Sends a chunk to the decoder when one is full.
    pub fn push(&mut self, samples: &[C32], gap: bool) {
        // a gap (blocks lost before this one) needs nothing here: the decoder's stitching
        // finds the pieces that don't join and leaves a hole in the sound there
        let _ = gap;
        self.rec.reserve(samples.len() * 2);
        for s in samples {
            self.rec.push((s.re * 128.0).round().clamp(-128.0, 127.0) as i8 as u8);
            self.rec.push((s.im * 128.0).round().clamp(-128.0, 127.0) as i8 as u8);
        }
        if self.rec.len() >= (CHUNK_SECS * RATE as f64) as usize * 2 {
            let carry = self.rec[self.rec.len() - CARRY * 2..].to_vec();
            let chunk = std::mem::replace(&mut self.rec, carry);
            if let Some(tx) = &self.tx {
                match tx.try_send(chunk) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => self.dropped += 1,
                    Err(TrySendError::Disconnected(_)) => self.tx = None,
                }
            }
        }
    }
}

impl Drop for RadioPlayer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        self.tx = None;
    }
}

fn set_status(status: &Arc<Mutex<crate::engine::Status>>, f: impl FnOnce(&mut RadioStatus)) {
    let mut st = status.lock();
    let c = st.catv.get_or_insert_with(Default::default);
    if let Some(r) = c.radio.as_mut() {
        f(r);
        c.serial += 1;
    }
}

fn decode_loop(
    rx: Receiver<Vec<u8>>,
    freq: u64,
    sid: u16,
    name: String,
    pcm: Arc<Mutex<VecDeque<[f32; 2]>>>,
    status: Arc<Mutex<crate::engine::Status>>,
    stop: Arc<AtomicBool>,
) {
    let threads = decode_threads();
    let mut mapping = None;
    let mut passes_now = LIVE_PASSES;
    let mut parser = super::ts::TsParser::new();
    let mut dec: Option<RadioDecoder> = None;
    // joined TS: packets before `fed` have gone to the decoder; the tail is kept so the
    // next chunk (which starts CARRY samples earlier) can be joined onto it
    let mut all: Vec<[u8; 188]> = Vec::new();
    let mut fed = 0usize;
    let mut chunks = 0u32;
    while let Ok(chunk) = rx.recv() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        chunks += 1;
        let t0 = std::time::Instant::now();
        // (CATV_PASSES overrides)
        let passes = std::env::var("CATV_PASSES").ok().and_then(|v| v.parse().ok()).unwrap_or(passes_now);
        let d = decode_recording(&chunk, freq, &mut mapping, threads, Some(passes));
        drop(chunk);
        let took = t0.elapsed().as_secs_f32();
        // a PC that can't keep up gets fewer passes: some damage sounds better than gaps
        let load = took / CHUNK_SECS as f32;
        if load > 0.75 {
            passes_now = (passes_now - 1).max(1);
        } else if load < 0.45 {
            passes_now = (passes_now + 1).min(LIVE_PASSES);
        }
        let fail = if d.total > 0 { d.failed as f32 / d.total as f32 } else { 1.0 };
        if all.is_empty() {
            all = d.packets;
        } else {
            stitch(&mut all, d.packets);
        }
        // hold back the packets the next chunk's overlap may still improve
        let hold = (CARRY as f64 / RATE as f64 * 6.9e6 * 8.0 / 204.0 / 8.0) as usize + 500;
        let upto = all.len().saturating_sub(hold);
        if upto > fed {
            for p in &all[fed..upto] {
                if dec.is_none() {
                    parser.push(p);
                }
            }
            if dec.is_none() {
                if let Some(es) = parser.info.services.get(&sid).and_then(|s| s.streams.iter().find(|e| e.playable())) {
                    dec = RadioDecoder::new(es);
                }
            }
            if let Some(dec) = dec.as_mut() {
                let before = dec.counts();
                for p in &all[fed..upto] {
                    dec.push(p);
                }
                let n = dec.counts();
                let lost = (n.patched + n.lost) - (before.patched + before.lost);
                let frames = n.ok - before.ok + lost;
                let out = dec.take_pcm(false);
                pcm.lock().extend(out.frames);
                let buffered = pcm.lock().len() as f32 / OUT_RATE as f32;
                let detail = format!(
                    "{}; MER {:.1} dB, {:.0} % of TS packets unrepairable, {} joins missed",
                    dec.stats(),
                    d.mer_db,
                    fail * 100.0,
                    d.breaks
                );
                set_status(&status, |r| {
                    r.state = if load > 1.0 {
                        format!("Playing (decoding is {:.1}× slower than real time: expect gaps)", load)
                    } else {
                        "Playing".into()
                    };
                    r.detail = detail;
                    r.buffered_s = buffered;
                    r.load = load;
                    r.loss = if frames > 0 { lost as f32 / frames as f32 } else { 0.0 };
                });
            }
            fed = upto;
            // drop what can't be joined onto any more
            if fed > 40_000 {
                all.drain(..fed - 20_000);
                fed = 20_000;
            }
        }
        if dec.is_none() {
            let service = parser.info.services.get(&sid);
            let st = if let Some(s) = service.filter(|s| !s.streams.is_empty()) {
                // the PMT is there, but has no sound the player can decode
                let kinds: Vec<_> = s.streams.iter().map(|e| e.kind_name()).collect();
                format!("Can't play {name}: its format isn't supported ({})", kinds.join(", "))
            } else if service.is_some() {
                format!("Waiting for the PMT of {name} ({chunks} chunks, {:.0} % unrepairable)", fail * 100.0)
            } else {
                format!("Looking for service {sid} ({chunks} chunks, {:.0} % unrepairable)", fail * 100.0)
            };
            set_status(&status, |r| r.state = st);
        }
    }
}

fn feed_loop(audio: Arc<AudioShared>, pcm: Arc<Mutex<VecDeque<[f32; 2]>>>, stop: Arc<AtomicBool>) {
    audio.clear();
    let mut started = false;
    // when there was first enough to start
    let mut ready: Option<std::time::Instant> = None;
    let mut buf: Vec<[f32; 2]> = Vec::with_capacity(4800);
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let mut q = pcm.lock();
        // start (also again, after running out) once two seconds are ready, and a little later:
        // chunks arrive every CHUNK_SECS, now and then a bit late
        started &= !q.is_empty();
        if !started {
            if q.len() < OUT_RATE as usize * 2 {
                ready = None;
                continue;
            }
            if ready.get_or_insert_with(std::time::Instant::now).elapsed().as_secs_f32() < MARGIN_SECS {
                continue;
            }
            started = true;
            ready = None;
        }
        // keep the output queue around its 0.1 s target (audio.rs trims its resampling rate
        // to hold that; it drops anything above 0.5 s). 0.12 s here: it drains by ~0.02 s
        // between two visits.
        let want = (OUT_RATE as usize * 12 / 100).saturating_sub(audio.queued());
        let n = want.min(q.len());
        if n == 0 {
            continue;
        }
        buf.clear();
        buf.extend(q.drain(..n));
        drop(q);
        audio.push(&buf);
    }
    audio.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// TS packets of PID 0x100, 48 kHz Layer II: 40 silent frames of 576 bytes, two in each PES.
    fn mp2_packets() -> Vec<[u8; 188]> {
        let mut out: Vec<[u8; 188]> = Vec::new();
        for n in 0..20u64 {
            let t = 90_000 + n * 2 * 2160;
            let mut pes = vec![0, 0, 1, 0xC0, 0, 0, 0x80, 0x80, 5];
            pes.extend([0x21 | (t >> 29) as u8 & 0x0E, (t >> 22) as u8, (t >> 14) as u8 | 1, (t >> 7) as u8, (t << 1) as u8 | 1]);
            // 192 kbit/s stereo
            pes.extend(mp2::silent(0xFFFD_A400, 576));
            pes.extend(mp2::silent(0xFFFD_A400, 576));
            for (k, part) in pes.chunks(184).enumerate() {
                let mut p = [0xFF; 188];
                let stuff = 184 - part.len();
                p[..4].copy_from_slice(&[0x47, if k == 0 { 0x41 } else { 1 }, 0, 0x10 | (out.len() % 16) as u8]);
                if stuff > 0 {
                    p[3] |= 0x20;
                    p[4] = stuff as u8 - 1;
                    if stuff > 1 {
                        p[5] = 0;
                    }
                }
                p[4 + stuff..].copy_from_slice(part);
                out.push(p);
            }
        }
        out
    }

    fn play(packets: &[[u8; 188]]) -> (Counts, usize) {
        let mut dec = RadioDecoder::new(&EsInfo { pid: 0x100, stream_type: 3, ..Default::default() }).unwrap();
        for p in packets {
            dec.push(p);
        }
        (dec.counts(), dec.take_pcm(true).frames.len())
    }

    #[test]
    fn damage_keeps_the_timing() {
        let good = mp2_packets();
        let (n, len) = play(&good);
        // the last PES packet is still waiting for its end
        assert_eq!((n.ok, n.patched, n.lost, len), (38, 0, 0, 38 * MP2_FRAME));
        for (from, count) in [(9, 1), (14, 1), (20, 3), (28, 7), (41, 12), (50, 30)] {
            // damaged: errors all over, but marked
            let mut bad = good.clone();
            for p in &mut bad[from..from + count] {
                p[1] |= 0x80;
                p.iter_mut().skip(4).step_by(9).for_each(|b| *b ^= 0x5A);
            }
            let (n, len) = play(&bad);
            assert_eq!(len, 38 * MP2_FRAME, "{count} damaged from {from}");
            // (a single one can fall into the unused end of a frame)
            assert!(count == 1 || n.lost > 0, "{count} damaged from {from}");
            // missing altogether
            let mut gone = good.clone();
            gone.drain(from..from + count);
            assert_eq!(play(&gone).1, 38 * MP2_FRAME, "{count} missing from {from}");
        }
    }

    #[test]
    fn stitch_joins_with_many_errors() {
        let mut seed = 7u32;
        let mut rnd = || {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            seed >> 16
        };
        let sent: Vec<[u8; 188]> = (0..3000).map(|_| {
            let mut p: [u8; 188] = std::array::from_fn(|_| rnd() as u8);
            (p[0], p[1]) = (0x47, 1);
            p
        }).collect();
        // half of the packets are errored in either copy
        let mut copy = |r: std::ops::Range<usize>| -> Vec<[u8; 188]> {
            sent[r].iter().map(|p| {
                let mut p = *p;
                if rnd() % 2 == 0 {
                    p[1] |= 0x80;
                    p[50] ^= 1;
                }
                p
            }).collect()
        };
        for start in [1000, 1200, 1400, 1600, 1800] {
            let mut all = copy(0..2000);
            assert!(stitch(&mut all, copy(start..3000)), "from {start}");
            assert_eq!(all.len(), 3000);
            assert!(all.iter().zip(&sent).all(|(a, s)| a == s || a[1] & 0x80 != 0));
        }
    }
}
