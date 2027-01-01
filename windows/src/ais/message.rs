//! What AIS messages say (ITU-R M.1371-5, annex 8).
//!
//! A message begins with its type (6 bits), a repeat count (2) and the sender's number, the MMSI
//! (30). What follows depends on the type. Nearly every field has a value for "not known";
//! [`decode`] turns those into None.

/// What sends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Big ships have to carry it: 12.5 W, every few seconds
    #[default]
    ClassA,
    /// Small ships and yachts: 2 to 5 W, less often
    ClassB,
    /// on the coast
    Base,
    /// Search and rescue
    Aircraft,
    /// A buoy, beacon or light ("aid to navigation")
    Mark,
    /// A transmitter that calls for help: from a life raft, or of somebody who fell in the water
    Distress,
}

impl Kind {
    pub fn is_ship(self) -> bool {
        matches!(self, Kind::ClassA | Kind::ClassB)
    }
    pub fn name(self) -> &'static str {
        match self {
            Kind::ClassA => "ship",
            Kind::ClassB => "small ship",
            Kind::Base => "coast station",
            Kind::Aircraft => "rescue aircraft",
            Kind::Mark => "buoy or beacon",
            Kind::Distress => "emergency beacon",
        }
    }
    /// What the number alone tells. None: a ship, or something that only its messages tell.
    fn of(mmsi: u32) -> Option<Self> {
        match mmsi / 1_000_000 {
            970 | 972 | 974 => Some(Kind::Distress),
            990..=999 => Some(Kind::Mark),
            111 => Some(Kind::Aircraft),
            0..=9 => Some(Kind::Base),
            _ => None,
        }
    }
}

/// Everything that one message tells. What it doesn't is None.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// 1 to 27
    pub number: u8,
    pub mmsi: u32,
    /// None: this message doesn't show it
    pub kind: Option<Kind>,
    /// latitude and longitude, degrees
    pub place: Option<(f64, f64)>,
    /// better than 10 m, by the sender's own account
    pub exact: bool,
    pub speed_kt: Option<f32>,
    /// over the ground, degrees
    pub course: Option<f32>,
    /// where the bow points, degrees
    pub heading: Option<f32>,
    /// degrees a minute, to the right if positive
    pub turn: Option<f32>,
    /// see [`status`]
    pub status: Option<u8>,
    pub alt_m: Option<u16>,
    pub name: Option<String>,
    pub callsign: Option<String>,
    pub imo: Option<u32>,
    /// see [`ship_type`]
    pub ship_type: Option<u8>,
    /// from the antenna to the bow, stern, port and starboard side, metres
    pub size: Option<[u16; 4]>,
    pub draught_m: Option<f32>,
    pub destination: Option<String>,
    /// month, day, hour, minute (UTC)
    pub eta: Option<(u8, u8, u8, u8)>,
    /// see [`mark`]
    pub mark: Option<u8>,
    /// the buoy isn't where it belongs
    pub adrift: bool,
    /// there is no buoy: a station on the coast sends this for a place on the map
    pub only_virtual: bool,
    /// said to everybody
    pub text: Option<String>,
    /// UTC of a coast station
    pub clock: Option<String>,
}

/// Reads fields from the bytes, highest bit first. Beyond the end everything is 0.
struct Bits<'a>(&'a [u8]);

impl Bits<'_> {
    fn len(&self) -> usize {
        self.0.len() * 8
    }
    fn get(&self, from: usize, n: usize) -> u32 {
        (from..from + n).fold(0, |v, i| v << 1 | (self.0.get(i / 8).copied().unwrap_or(0) >> (7 - i % 8) & 1) as u32)
    }
    fn signed(&self, from: usize, n: usize) -> i32 {
        (self.get(from, n) << (32 - n)) as i32 >> (32 - n)
    }
    /// `n` characters of 6 bits. "@" ends the text, blanks at the end don't count.
    fn text(&self, from: usize, n: usize) -> Option<String> {
        let n = n.min(self.len().saturating_sub(from) / 6);
        let s: String = (0..n)
            .map(|k| self.get(from + 6 * k, 6) as u8)
            .map(|c| if c < 32 { c + 64 } else { c } as char)
            .take_while(|c| *c != '@')
            .collect();
        let s = s.trim();
        (!s.is_empty()).then(|| s.into())
    }
    /// Longitude, then latitude, in 1/10000 (or 1/10) of a minute.
    fn place(&self, from: usize, coarse: bool) -> Option<(f64, f64)> {
        let (bits, unit) = if coarse { ((18, 17), 600.0) } else { ((28, 27), 600_000.0) };
        let lon = self.signed(from, bits.0) as f64 / unit;
        let lat = self.signed(from + bits.0, bits.1) as f64 / unit;
        // 181 and 91 stand for "not known"
        (lon.abs() <= 180.0 && lat.abs() <= 90.0).then_some((lat, lon))
    }
    fn speed(&self, from: usize) -> Option<f32> {
        Some(self.get(from, 10)).filter(|v| *v < 1023).map(|v| v as f32 / 10.0)
    }
    fn course(&self, from: usize) -> Option<f32> {
        Some(self.get(from, 12)).filter(|v| *v < 3600).map(|v| v as f32 / 10.0)
    }
    fn heading(&self, from: usize) -> Option<f32> {
        Some(self.get(from, 9)).filter(|v| *v < 360).map(|v| v as f32)
    }
    fn size(&self, from: usize) -> Option<[u16; 4]> {
        let s = [self.get(from, 9), self.get(from + 9, 9), self.get(from + 18, 6), self.get(from + 24, 6)].map(|v| v as u16);
        (s != [0; 4]).then_some(s)
    }
    fn ship_type(&self, from: usize) -> Option<u8> {
        Some(self.get(from, 8) as u8).filter(|t| *t != 0)
    }
}

/// Lengths a message of a type can have, in bytes. Together with the checksum this keeps out what
/// looks like a message by chance.
fn lengths(number: u32) -> std::ops::RangeInclusive<usize> {
    match number {
        1..=4 | 9 | 11 | 18 => 21..=21,
        5 => 53..=53,
        19 => 39..=39,
        21 => 34..=45,
        24 => 20..=21,
        27 => 12..=12,
        6 | 8 | 12 | 14 | 17 | 25 | 26 => 5..=132,
        7 | 13 | 10 | 15 | 16 | 20 | 22 | 23 => 9..=21,
        // not in use
        _ => 1..=0,
    }
}

/// Reads a message (without its checksum). None if it can't be one.
pub fn decode(bytes: &[u8]) -> Option<Report> {
    let b = Bits(bytes);
    let number = b.get(0, 6);
    let mmsi = b.get(8, 30);
    if !lengths(number).contains(&bytes.len()) || mmsi == 0 || mmsi > 999_999_999 {
        return None;
    }
    let mut r = Report { number: number as u8, mmsi, kind: Kind::of(mmsi), ..Default::default() };
    let usual = |k| Some(Kind::of(mmsi).unwrap_or(k));
    match number {
        1..=3 => {
            r.kind = usual(Kind::ClassA);
            r.status = Some(b.get(38, 4) as u8).filter(|s| *s != 15);
            // the field holds 4.733 times the root of it; ±127: turns, but doesn't know how fast
            r.turn = Some(b.signed(42, 8)).filter(|t| t.abs() < 127).map(|t| (t as f32 / 4.733).powi(2) * t.signum() as f32);
            r.speed_kt = b.speed(50);
            r.exact = b.get(60, 1) == 1;
            r.place = b.place(61, false);
            r.course = b.course(116);
            r.heading = b.heading(128);
        }
        4 | 11 => {
            if number == 4 {
                r.kind = Some(Kind::Base);
            }
            r.exact = b.get(78, 1) == 1;
            r.place = b.place(79, false);
            let (y, mo, d) = (b.get(38, 14), b.get(52, 4), b.get(56, 5));
            let (h, mi, s) = (b.get(61, 5), b.get(66, 6), b.get(72, 6));
            r.clock = (y > 0 && mo > 0 && d > 0 && h < 24 && mi < 60 && s < 60).then(|| format!("{y}-{mo:02}-{d:02} {h:02}:{mi:02}:{s:02} UTC"));
        }
        5 => {
            r.kind = usual(Kind::ClassA);
            r.imo = Some(b.get(40, 30)).filter(|i| *i != 0);
            r.callsign = b.text(70, 7);
            r.name = b.text(112, 20);
            r.ship_type = b.ship_type(232);
            r.size = b.size(240);
            let (mo, d, h, mi) = (b.get(274, 4), b.get(278, 5), b.get(283, 5), b.get(288, 6));
            r.eta = ((1..=12).contains(&mo) && d > 0 && h < 24 && mi < 60).then_some((mo as u8, d as u8, h as u8, mi as u8));
            r.draught_m = Some(b.get(294, 8)).filter(|d| *d != 0).map(|d| d as f32 / 10.0);
            r.destination = b.text(302, 20);
        }
        9 => {
            r.kind = Some(Kind::Aircraft);
            r.alt_m = Some(b.get(38, 12)).filter(|a| *a < 4095).map(|a| a as u16);
            // whole knots here
            r.speed_kt = Some(b.get(50, 10)).filter(|v| *v < 1023).map(|v| v as f32);
            r.exact = b.get(60, 1) == 1;
            r.place = b.place(61, false);
            r.course = b.course(116);
        }
        14 => r.text = b.text(40, 161),
        18 | 19 => {
            r.kind = usual(Kind::ClassB);
            r.speed_kt = b.speed(46);
            r.exact = b.get(56, 1) == 1;
            r.place = b.place(57, false);
            r.course = b.course(112);
            r.heading = b.heading(124);
            if number == 19 {
                r.name = b.text(143, 20);
                r.ship_type = b.ship_type(263);
                r.size = b.size(271);
            }
        }
        21 => {
            r.kind = Some(Kind::Mark);
            r.mark = Some(b.get(38, 5) as u8);
            r.name = b.text(43, 20).map(|n| if n.len() == 20 { n + &b.text(272, 14).unwrap_or_default() } else { n });
            r.exact = b.get(163, 1) == 1;
            r.place = b.place(164, false);
            r.size = b.size(219);
            // only if the second of the message's time says that the position is a real one
            r.adrift = b.get(253, 6) < 60 && b.get(259, 1) == 1;
            r.only_virtual = b.get(269, 1) == 1;
        }
        24 => match b.get(38, 2) {
            0 => r.name = b.text(40, 20),
            1 => {
                r.kind = usual(Kind::ClassB);
                r.ship_type = b.ship_type(40);
                r.callsign = b.text(90, 7);
                // a ship's boat (98…) gives its mother ship's number here instead
                r.size = b.size(132).filter(|_| mmsi / 10_000_000 != 98);
            }
            _ => {}
        },
        27 => {
            r.kind = usual(Kind::ClassA);
            r.exact = b.get(38, 1) == 1;
            r.status = Some(b.get(40, 4) as u8).filter(|s| *s != 15);
            r.place = b.place(44, true);
            r.speed_kt = Some(b.get(79, 6)).filter(|v| *v < 63).map(|v| v as f32);
            r.course = Some(b.get(85, 9)).filter(|v| *v < 360).map(|v| v as f32);
        }
        _ => {}
    }
    Some(r)
}

/// What kind of message, in words.
pub fn title(number: u8) -> &'static str {
    match number {
        1..=3 => "Position",
        4 => "Coast station",
        5 => "Ship and voyage",
        6 => "Data for one ship",
        7 | 13 => "Confirmation",
        8 => "Data for everybody",
        9 => "Rescue aircraft",
        10 => "Question for the time",
        11 => "Time",
        12 => "Text for one ship",
        14 => "Text for everybody",
        15 => "Question",
        16 | 20 | 22 | 23 => "Organisation of the channel",
        17 => "Corrections for GPS",
        18 => "Position (small ship)",
        19 => "Position and ship (small ship)",
        21 => "Buoy or beacon",
        24 => "Small ship",
        25 | 26 => "Short data",
        27 => "Position (long range)",
        _ => "Unknown",
    }
}

/// What the ship says it is doing. Somebody on board has to set it, so it is often out of date.
pub fn status(s: u8) -> &'static str {
    match s {
        0 => "under way using engine",
        1 => "at anchor",
        2 => "not under command",
        3 => "restricted manoeuvrability",
        4 => "constrained by its draught",
        5 => "moored",
        6 => "aground",
        7 => "fishing",
        8 => "under way sailing",
        11 => "towing astern",
        12 => "pushing ahead or towing alongside",
        14 => "EMERGENCY beacon active",
        _ => "",
    }
}

/// The groups that the map has colours for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Cargo,
    Tanker,
    Passenger,
    /// tugs, pilots, lifeboats, dredgers, police, ...
    Working,
    Fishing,
    /// sailing and motor yachts
    Pleasure,
    Other,
}

pub fn group(ship_type: Option<u8>) -> Group {
    match ship_type.unwrap_or(0) {
        30 => Group::Fishing,
        36 | 37 => Group::Pleasure,
        31..=35 | 50..=59 => Group::Working,
        40..=49 | 60..=69 => Group::Passenger,
        70..=79 => Group::Cargo,
        80..=89 => Group::Tanker,
        _ => Group::Other,
    }
}

pub fn ship_type(t: u8) -> &'static str {
    match t {
        20..=29 => "wing in ground craft",
        30 => "fishing",
        31 | 32 => "towing",
        33 => "dredger",
        34 => "diving vessel",
        35 => "military",
        36 => "sailing",
        37 => "pleasure craft",
        40..=49 => "high speed craft",
        50 => "pilot",
        51 => "search and rescue",
        52 => "tug",
        53 => "port tender",
        54 => "anti-pollution",
        55 => "law enforcement",
        56 | 57 => "local vessel",
        58 => "medical transport",
        59 => "ship of a neutral state",
        60..=69 => "passenger",
        70..=79 => "cargo",
        80..=89 => "tanker",
        _ => "other",
    }
}

/// Kinds of buoys and beacons.
pub fn mark(m: u8) -> &'static str {
    match m {
        1 => "reference point",
        2 => "radar beacon (RACON)",
        3 => "structure at sea",
        4 => "wreck marking",
        5..=8 => "light",
        9..=19 => "beacon",
        20..=23 => "cardinal buoy",
        24 | 25 => "channel buoy",
        26 | 27 => "preferred channel buoy",
        28 => "buoy: isolated danger",
        29 => "buoy: safe water",
        30 => "buoy: special mark",
        31 => "light vessel or large buoy",
        _ => "aid to navigation",
    }
}

/// A message the way AIS receivers pass it on: "!AIVDM" sentences (NMEA 0183), which most programs
/// for ships can read. `channel`: 'A' or 'B'.
pub fn sentences(bytes: &[u8], channel: char, sequence: u32) -> Vec<String> {
    let b = Bits(bytes);
    let n = b.len().div_ceil(6);
    let fill = n * 6 - b.len();
    let letters: Vec<u8> = (0..n).map(|k| b.get(6 * k, 6) as u8).map(|v| if v < 40 { v + 48 } else { v + 56 }).collect();
    let parts: Vec<&[u8]> = letters.chunks(60).collect();
    (parts.iter().enumerate())
        .map(|(i, p)| {
            let last = i + 1 == parts.len();
            let id = if parts.len() > 1 { (sequence % 10).to_string() } else { String::new() };
            let body = format!("AIVDM,{},{},{id},{channel},{},{}", parts.len(), i + 1, String::from_utf8_lossy(p), if last { fill } else { 0 });
            let sum = body.bytes().fold(0, |a, c| a ^ c);
            format!("!{body}*{sum:02X}")
        })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Bytes from the letters of an "!AIVDM" sentence.
    fn letters(s: &str, fill: usize) -> Vec<u8> {
        let bits: Vec<u8> = s.bytes().map(|c| if c >= 96 { c - 56 } else { c - 48 }).flat_map(|v| (0..6).rev().map(move |i| v >> i & 1)).collect();
        bits[..bits.len() - fill].chunks(8).filter(|c| c.len() == 8).map(|c| c.iter().fold(0, |v, b| v << 1 | b)).collect()
    }

    /// Well-known examples from the descriptions of the format, with what others read in them.
    #[test]
    fn published_examples() {
        let r = decode(&letters("177KQJ5000G?tO`K>RA1wUbN0TKH", 0)).unwrap();
        assert_eq!((r.number, r.mmsi, r.status, r.kind), (1, 477_553_000, Some(5), Some(Kind::ClassA)));
        let (lat, lon) = r.place.unwrap();
        assert!((lat - 47.58283).abs() < 1e-4 && (lon + 122.34583).abs() < 1e-4, "{lat} {lon}");
        assert_eq!((r.speed_kt, r.course, r.heading, r.turn), (Some(0.0), Some(51.0), Some(181.0), Some(0.0)));

        let r = decode(&letters("55?MbV02;H;s<HtKR20EHE:0@T4@Dn2222222216L961O5Gf0NSQEp6ClRp888888888880", 2)).unwrap();
        assert_eq!((r.mmsi, r.imo, r.callsign.as_deref(), r.name.as_deref()), (351_759_000, Some(9_134_270), Some("3FOF8"), Some("EVER DIADEM")));
        assert_eq!((r.ship_type, r.size, r.draught_m, r.destination.as_deref()), (Some(70), Some([225, 70, 1, 31]), Some(12.2), Some("NEW YORK")));
        assert_eq!(r.eta, Some((5, 15, 14, 0)));
    }

    #[test]
    fn sentences_are_the_usual_ones() {
        let m = letters("177KQJ5000G?tO`K>RA1wUbN0TKH", 0);
        assert_eq!(sentences(&m, 'B', 0), ["!AIVDM,1,1,,B,177KQJ5000G?tO`K>RA1wUbN0TKH,0*5C"]);
        let long = letters("55?MbV02;H;s<HtKR20EHE:0@T4@Dn2222222216L961O5Gf0NSQEp6ClRp888888888880", 2);
        let s = sentences(&long, 'A', 3);
        assert_eq!(s.len(), 2);
        assert!(s[0].starts_with("!AIVDM,2,1,3,A,55?MbV02") && s[1].contains(",2,2,3,A,") && s[1].contains(",2*"), "{s:?}");
    }

    /// "Not known" in every field, and lengths that don't exist.
    #[test]
    fn unknown_values() {
        use crate::ais::example::*;
        let r = decode(&position(1, 244_000_001, 15, None, 102.3, 360.0, 511, Some(0))).unwrap();
        assert_eq!((r.place, r.speed_kt, r.course, r.heading, r.status), (None, None, None, None, None));
        let m = position(1, 244_000_001, 0, Some((-33.9, -70.5)), 12.3, 270.5, 269, Some(-20));
        assert_eq!(decode(&m[..20]), None);
        let r = decode(&m).unwrap();
        let (lat, lon) = r.place.unwrap();
        assert!((lat + 33.9).abs() < 1e-5 && (lon + 70.5).abs() < 1e-5);
        assert_eq!((r.speed_kt, r.course, r.turn.map(f32::round)), (Some(12.3), Some(270.5), Some(-20.0)));
    }

    #[test]
    fn numbers_tell_what_it_is() {
        for (mmsi, k) in [(970_012_345, Some(Kind::Distress)), (992_441_000, Some(Kind::Mark)), (2_442_000, Some(Kind::Base)), (111_244_500, Some(Kind::Aircraft)), (244_000_001, None)] {
            assert_eq!(Kind::of(mmsi), k);
        }
        assert_eq!((group(Some(71)), group(Some(36)), group(None)), (Group::Cargo, Group::Pleasure, Group::Other));
    }
}
