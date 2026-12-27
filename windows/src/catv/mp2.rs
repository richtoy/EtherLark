//! MPEG-1/2 Layer II frames that arrive damaged.
//!
//! The decoder can't tell: Layer II protects at most its bit allocation with a CRC, and wrong
//! sample bits decode to short loud tones ("chirps"). But the layout of a frame is simple, and the
//! transport stream says which bytes can't be trusted:
//!
//! ```text
//! header | CRC | bit allocation | scfsi | scale factors | 12 granules of 2 ms (at 48 kHz)
//! ```
//!
//! Damage up to the scale factors spoils the frame. Damage after them only spoils the granules it
//! touches, as each has a fixed place: [`quieten`] sets those to zero, and the caller fills the
//! hole in the sound (see `conceal`).

/// Quantisation classes, ISO/IEC 11172-3 table B.4: levels, and bits of one code. The grouped
/// ones (3, 5 and 9 levels) hold three samples in one code.
const CLASS: [(u32, u32); 17] = [
    (3, 5), (5, 7), (7, 3), (9, 10), (15, 4), (31, 5), (63, 6), (127, 7), (255, 8), (511, 9),
    (1023, 10), (2047, 11), (4095, 12), (8191, 13), (16383, 14), (32767, 15), (65535, 16),
];

/// Allocation tables B.2a-d and 13818-3 B.1 share these rows: bits of the allocation code, and
/// the class of each non-zero code.
const ROW: [(u32, &[u8]); 8] = [
    (2, &[0, 1, 16]),
    (2, &[0, 1, 3]),
    (3, &[0, 1, 3, 4, 5, 6, 7]),
    (3, &[0, 1, 2, 3, 4, 5, 16]),
    (4, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]),
    (4, &[0, 1, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]),
    (4, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16]),
    (4, &[0, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16]),
];

/// The row of subband `sb` in the frame's allocation table; None above its last subband.
fn row(table: usize, sb: usize) -> Option<usize> {
    let (limit, r) = match table {
        // B.2a (27 subbands) and B.2b (30)
        0 | 1 => (if table == 0 { 27 } else { 30 }, match sb { 0..=2 => 7, 3..=10 => 6, 11..=22 => 3, _ => 0 }),
        // B.2c (8) and B.2d (12)
        2 | 3 => (if table == 2 { 8 } else { 12 }, if sb < 2 { 5 } else { 2 }),
        // MPEG-2 low sample rates
        _ => (30, match sb { 0..=3 => 4, 4..=10 => 2, _ => 1 }),
    };
    (sb < limit).then_some(r)
}

/// What a Layer II frame header says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub len: usize,
    pub rate: u32,
    mpeg1: bool,
    bitrate: u32,
    channels: usize,
    /// first subband coded for both channels together
    bound: usize,
    has_crc: bool,
}

/// Bits of a header that stay the same from frame to frame.
const KEY: u32 = 0xFFFF_FC00;

pub fn word(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

/// Same stream (version, layer, bit rate, sample rate) as header word `key`?
pub fn same_stream(w: u32, key: u32) -> bool {
    (w ^ key) & KEY == 0
}

pub fn header(w: u32) -> Option<Header> {
    const BR1: [u32; 15] = [0, 32, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384];
    const BR2: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
    let (version, layer) = ((w >> 19) & 3, (w >> 17) & 3); // version 3 = MPEG-1, layer 2 = Layer II
    let (bi, si) = (((w >> 12) & 15) as usize, ((w >> 10) & 3) as usize);
    if w >> 21 != 0x7FF || layer != 2 || version == 1 || bi == 0 || bi == 15 || si == 3 {
        return None;
    }
    let mpeg1 = version == 3;
    let bitrate = if mpeg1 { BR1[bi] } else { BR2[bi] };
    let rate = [44_100, 48_000, 32_000][si] >> match version { 3 => 0, 2 => 1, _ => 2 };
    let (mode, ext) = ((w >> 6) & 3, (w >> 4) & 3);
    Some(Header {
        len: (144_000 * bitrate / rate + ((w >> 9) & 1)) as usize,
        rate,
        mpeg1,
        bitrate,
        channels: if mode == 3 { 1 } else { 2 },
        bound: if mode == 1 { 4 * (ext as usize + 1) } else { 32 },
        has_crc: w & 0x1_0000 == 0,
    })
}

fn get(b: &[u8], pos: &mut usize, n: u32) -> Option<u32> {
    let mut v = 0;
    for _ in 0..n {
        v = v << 1 | (*b.get(*pos / 8)? >> (7 - *pos % 8) & 1) as u32;
        *pos += 1;
    }
    Some(v)
}

fn put(b: &mut [u8], pos: &mut usize, n: u32, v: u32) {
    for i in (0..n).rev() {
        let m = 0x80 >> (*pos % 8);
        if v >> i & 1 == 1 { b[*pos / 8] |= m } else { b[*pos / 8] &= !m }
        *pos += 1;
    }
}

/// Where the parts of a frame lie.
struct Layout {
    /// bit position of the first granule
    samples: usize,
    /// (bits, code for silence) of each code in a granule
    codes: Vec<(u32, u32)>,
    granule_bits: usize,
}

/// Reads the bit allocation; None if the frame contradicts itself or its CRC.
fn layout(f: &[u8], h: &Header) -> Option<Layout> {
    let per_channel = h.bitrate / h.channels as u32;
    let table = match (h.mpeg1, per_channel) {
        (false, _) => 4,
        (_, ..=48) => if h.rate == 32_000 { 3 } else { 2 },
        (_, ..=80) => 0,
        _ => usize::from(h.rate != 48_000),
    };
    let mut pos = if h.has_crc { 48 } else { 32 };
    // class of each subband and channel; a subband above `bound` has one code for both
    let mut class: Vec<[Option<u8>; 2]> = Vec::with_capacity(30);
    for sb in 0..32 {
        let Some(r) = row(table, sb) else { break };
        let (bits, classes) = ROW[r];
        let mut c = [None; 2];
        for ch in 0..if sb < h.bound { h.channels } else { 1 } {
            let a = get(f, &mut pos, bits)? as usize;
            c[ch] = if a == 0 { None } else { Some(*classes.get(a - 1)?) };
        }
        if sb >= h.bound {
            c[1] = c[0];
        }
        class.push(c);
    }
    let mut factors = 0;
    for c in class.iter().flat_map(|c| &c[..h.channels]).flatten() {
        let _ = c;
        factors += [3, 2, 1, 2][get(f, &mut pos, 2)? as usize];
    }
    if h.has_crc && crc(f, pos) != u16::from_be_bytes([f[4], f[5]]) {
        return None;
    }
    pos += 6 * factors;
    let mut codes = Vec::new();
    for (sb, c) in class.iter().enumerate() {
        for c in c[..if sb < h.bound { h.channels } else { 1 }].iter().flatten() {
            let (levels, bits) = CLASS[*c as usize];
            let mid = (levels - 1) / 2;
            if matches!(levels, 3 | 5 | 9) {
                codes.push((bits, mid * (1 + levels + levels * levels)));
            } else {
                codes.extend([(bits, mid); 3]);
            }
        }
    }
    let granule_bits = codes.iter().map(|c| c.0 as usize).sum();
    (pos + 12 * granule_bits <= f.len() * 8).then_some(Layout { samples: pos, codes, granule_bits })
}

/// CRC-16 over the last two header bytes and the bits from the allocation to the scfsi.
fn crc(f: &[u8], end: usize) -> u16 {
    let mut c = 0xFFFFu16;
    for p in (16..32).chain(48..end) {
        let bit = (f[p / 8] >> (7 - p % 8) & 1) as u16;
        c = if c >> 15 ^ bit == 1 { c << 1 ^ 0x8005 } else { c << 1 };
    }
    c
}

/// Silences the granules of `f` that hold bytes marked in `bad`. Returns the damaged granules as
/// a bit mask (0: the frame is sound), or None when the whole frame is lost.
pub fn quieten(f: &mut [u8], bad: &[bool], h: &Header) -> Option<u16> {
    let l = layout(f, h)?;
    if bad[..l.samples.div_ceil(8)].contains(&true) {
        return None;
    }
    let mut mask = 0;
    for g in 0..12 {
        let mut p = l.samples + g * l.granule_bits;
        if l.granule_bits > 0 && bad[p / 8..(p + l.granule_bits).div_ceil(8)].contains(&true) {
            mask |= 1 << g;
            for &(bits, zero) in &l.codes {
                put(f, &mut p, bits, zero);
            }
        }
    }
    Some(mask)
}

/// A silent frame of the stream with header word `w` (no CRC, nothing allocated).
pub fn silent(w: u32, len: usize) -> Vec<u8> {
    let mut f = vec![0; len];
    f[..4].copy_from_slice(&(w | 0x1_0000).to_be_bytes());
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quietens_only_what_is_damaged() {
        // 192 kbit/s stereo; subband 0 of both channels in class 0 (code 1: 3 levels, 5 bits)
        let mut f = silent(0xFFFD_A400, 576);
        let h = header(word(&f)).unwrap();
        assert_eq!((h.len, h.rate), (576, 48_000));
        put(&mut f, &mut 32, 8, 0x11);
        // allocation 32..208 (4 bits x 11, 3 x 12, 2 x 4 subbands), scfsi 2 x 2 bits, 2 x 3 factors
        let start = 32 + 2 * (44 + 36 + 8) + 4 + 36;
        let l = layout(&f, &h).unwrap();
        assert_eq!((l.samples, l.granule_bits), (start, 10));
        let mut bad = vec![false; 576];
        assert_eq!(quieten(&mut f, &bad, &h), Some(0));
        let g = 5;
        bad[(start + g * 10 + 5) / 8] = true;
        let mask = quieten(&mut f, &bad, &h).unwrap();
        assert!(mask >> g & 1 == 1 && mask.count_ones() <= 2);
        // three samples of the middle level: 1 + 3 + 9
        assert_eq!(get(&f, &mut (start + g * 10), 5), Some(13));
        bad[6] = true;
        assert_eq!(quieten(&mut f, &bad, &h), None);
    }
}
