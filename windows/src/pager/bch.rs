//! The error correction that POCSAG and FLEX share: BCH(31,21) plus a parity bit.
//!
//! Every 32-bit word carries 21 bits of information, 10 check bits and one even parity bit. That
//! repairs up to two wrong bits and notices three. POCSAG writes a word with its first bit at the
//! top. FLEX numbers them the other way round, so its words are turned over before and after.

/// x^10 + x^9 + x^8 + x^6 + x^5 + x^3 + 1
const POLY: u32 = 0x769;

/// Remainder of the 31 code bits (bit 31 down to bit 1 of the word).
fn syndrome(word: u32) -> u32 {
    let mut r = word >> 1;
    for i in (10..31).rev() {
        if r & (1 << i) != 0 {
            r ^= POLY << (i - 10);
        }
    }
    r
}

/// Adds check bits and parity to 21 bits of information (first bit = bit 20). The tests send with it.
#[cfg(test)]
pub fn encode(info: u32) -> u32 {
    let w = info << 11;
    let w = w | (syndrome(w) << 1);
    w | (w.count_ones() & 1)
}

/// Repairs a word: returns it with the number of bits changed, or None when it is beyond repair.
pub fn repair(word: u32) -> Option<(u32, u32)> {
    // for each remainder the one or two wrong bits that cause it (0 = no such pattern)
    static PATTERN: std::sync::LazyLock<Vec<u32>> = std::sync::LazyLock::new(|| {
        let mut t = vec![0u32; 1024];
        for i in 1..32 {
            t[syndrome(1 << i) as usize] = 1 << i;
            for j in 1..i {
                let e = 1 << i | 1 << j;
                t[syndrome(e) as usize] = e;
            }
        }
        t
    });
    let syn = syndrome(word);
    let e = PATTERN[syn as usize];
    if syn != 0 && e == 0 {
        return None;
    }
    let fixed = word ^ e;
    let flips = e.count_ones();
    // the parity bit may be the wrong one; with two others that makes three, which is too many
    match (fixed.count_ones() & 1, flips) {
        (0, n) => Some((fixed, n)),
        (_, n) if n < 2 => Some((fixed ^ 1, n + 1)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_words() {
        // POCSAG's idle and synchronisation words are valid code words themselves
        for w in [0x7A89_C197u32, 0x7CD2_15D8] {
            assert_eq!((repair(w), encode(w >> 11)), (Some((w, 0)), w));
        }
    }

    #[test]
    fn repairs_two_notices_three() {
        let w = encode(0x15_A5F3);
        for i in 0..32 {
            assert_eq!(repair(w ^ (1 << i)), Some((w, 1)));
            for j in 0..i {
                assert_eq!(repair(w ^ (1 << i) ^ (1 << j)), Some((w, 2)));
                for k in 0..j {
                    assert_eq!(repair(w ^ (1 << i) ^ (1 << j) ^ (1 << k)), None);
                }
            }
        }
    }
}
