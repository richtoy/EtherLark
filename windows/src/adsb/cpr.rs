//! Compact Position Reporting: how ADS-B sends a position in 2 × 17 bits.
//!
//! The globe is cut into zones about 670 km wide and a message holds only the place *inside* a
//! zone, to about 5 m. Which zone it is follows from two messages: "even" ones use 60 zones from pole to
//! pole and "odd" ones 59, so the two places drift apart in a way that differs for every zone.
//! Once a position is known, one message is enough: it is the nearest match to the last position.
//! On the ground the zones are four times smaller, which gives finer steps but four possible
//! answers; the receiver's own position picks one.

/// The position part of a message.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub odd: bool,
    /// place inside the zone, 0..2^17
    pub lat: u32,
    pub lon: u32,
}

const SCALE: f64 = 131_072.0;

/// Number of longitude zones at a latitude: 59 at the equator, 1 near the poles.
fn zones(lat: f64) -> f64 {
    use std::f64::consts::PI;
    let lat = lat.abs();
    if lat < 1e-9 {
        return 59.0;
    }
    if lat > 87.0 {
        return 1.0;
    }
    if lat == 87.0 {
        return 2.0;
    }
    let a = 1.0 - (PI / 30.0).cos();
    (2.0 * PI / (1.0 - a / lat.to_radians().cos().powi(2)).acos()).floor()
}

/// Position from an even and an odd message; `odd_newer` says which of them is the last one
/// (the result is where the aircraft was at that message). None when the two straddle a zone
/// border. `ground`: the reference position for surface messages.
pub fn global(even: Frame, odd: Frame, odd_newer: bool, ground: Option<(f64, f64)>) -> Option<(f64, f64)> {
    let turn = if ground.is_some() { 90.0 } else { 360.0 };
    let (le, lo) = (even.lat as f64 / SCALE, odd.lat as f64 / SCALE);
    let j = (59.0 * le - 60.0 * lo + 0.5).floor();
    let mut lat_e = turn / 60.0 * (j.rem_euclid(60.0) + le);
    let mut lat_o = turn / 59.0 * (j.rem_euclid(59.0) + lo);
    match ground {
        // surface: the answer or the one 90° further south, whichever is on the receiver's side
        Some((ref_lat, _)) => {
            if (lat_e - ref_lat).abs() > 45.0 {
                lat_e -= 90.0;
                lat_o -= 90.0;
            }
        }
        // airborne: 270..360 stands for the southern half
        None => {
            if lat_e >= 270.0 {
                lat_e -= 360.0;
            }
            if lat_o >= 270.0 {
                lat_o -= 360.0;
            }
        }
    }
    if lat_e.abs() > 90.0 || lat_o.abs() > 90.0 || zones(lat_e) != zones(lat_o) {
        return None;
    }
    let (lat, frame) = if odd_newer { (lat_o, odd) } else { (lat_e, even) };
    let nl = zones(lat);
    let n = (nl - odd_newer as u32 as f64).max(1.0);
    let (me, mo) = (even.lon as f64 / SCALE, odd.lon as f64 / SCALE);
    let m = (me * (nl - 1.0) - mo * nl + 0.5).floor();
    let mut lon = turn / n * (m.rem_euclid(n) + frame.lon as f64 / SCALE);
    if let Some((_, ref_lon)) = ground {
        // four answers, 90° apart: the nearest to the receiver
        lon += ((ref_lon - lon) / 90.0).round() * 90.0;
    }
    Some((lat, wrap(lon)))
}

/// Position from one message and a position less than half a zone away (180 NM airborne,
/// 45 NM on the ground).
pub fn local(f: Frame, near: (f64, f64), ground: bool) -> (f64, f64) {
    let turn = if ground { 90.0 } else { 360.0 };
    let i = f.odd as u32 as f64;
    // the zone whose copy of this place is nearest to the reference
    let nearest = |size: f64, cpr: u32, reference: f64| {
        let part = cpr as f64 / SCALE;
        size * ((reference / size - part).round() + part)
    };
    let lat = nearest(turn / (60.0 - i), f.lat, near.0);
    let lon = nearest(turn / (zones(lat) - i).max(1.0), f.lon, near.1);
    (lat, wrap(lon))
}

fn wrap(lon: f64) -> f64 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

/// Distance in km and bearing in degrees (0 = north) from `a` to `b` over a round Earth.
pub fn distance_bearing(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let (la, lb) = (a.0.to_radians(), b.0.to_radians());
    let dl = (b.1 - a.1).to_radians();
    let h = ((lb - la) / 2.0).sin().powi(2) + la.cos() * lb.cos() * (dl / 2.0).sin().powi(2);
    let y = dl.sin() * lb.cos();
    let x = la.cos() * lb.sin() - la.sin() * lb.cos() * dl.cos();
    (2.0 * 6371.0 * h.sqrt().min(1.0).asin(), y.atan2(x).to_degrees().rem_euclid(360.0))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The sender's side, for round trips.
    pub fn encode(lat: f64, lon: f64, odd: bool, ground: bool) -> Frame {
        let turn = if ground { 90.0 } else { 360.0 };
        let i = odd as u32 as f64;
        let code = |v: f64, size: f64| ((v.rem_euclid(size) / size * SCALE + 0.5).floor() as u32) & 0x1FFFF;
        let size = turn / (60.0 - i);
        let y = code(lat, size);
        // the longitude zones follow from the latitude as the receiver will see it
        let seen = size * ((lat / size).floor() + y as f64 / SCALE);
        Frame { odd, lat: y, lon: code(lon, turn / (zones(seen) - i).max(1.0)) }
    }

    fn near(a: (f64, f64), b: (f64, f64), km: f64) {
        let d = distance_bearing(a, b).0;
        assert!(d < km, "{a:?} {b:?}: {d} km");
    }

    #[test]
    fn book_examples() {
        let e = Frame { odd: false, lat: 93000, lon: 51372 };
        let o = Frame { odd: true, lat: 74158, lon: 50194 };
        near(global(e, o, false, None).unwrap(), (52.25720, 3.91937), 0.01);
        near(local(e, (52.258, 3.918), false), (52.25720, 3.91937), 0.01);
        // on the ground at Schiphol
        let e = Frame { odd: false, lat: 115609, lon: 116941 };
        let o = Frame { odd: true, lat: 39199, lon: 110269 };
        near(global(e, o, true, Some((51.990, 4.375))).unwrap(), (52.32061, 4.73473), 0.02);
    }

    #[test]
    fn round_trips_everywhere() {
        for lat in [-85.0, -52.3, -10.1, -0.01, 0.01, 23.4, 51.9, 52.4, 66.0, 86.9] {
            for lon in [-179.99, -120.5, -0.01, 0.01, 4.9, 90.2, 179.99] {
                let p = (lat, lon);
                let (e, o) = (encode(lat, lon, false, false), encode(lat, lon, true, false));
                for newer in [false, true] {
                    near(global(e, o, newer, None).unwrap(), p, 0.03);
                }
                near(local(o, (lat + 0.5, lon - 0.5), false), p, 0.03);
                let (e, o) = (encode(lat, lon, false, true), encode(lat, lon, true, true));
                let me = (lat + 0.2, lon + 0.2);
                near(global(e, o, true, Some(me)).unwrap(), p, 0.03);
                near(local(e, me, true), p, 0.03);
            }
        }
    }

    #[test]
    fn distances() {
        // Amsterdam to London
        let (d, b) = distance_bearing((52.309, 4.764), (51.470, -0.454));
        assert!((d - 370.0).abs() < 3.0 && (b - 257.0).abs() < 2.0, "{d} {b}");
    }
}
