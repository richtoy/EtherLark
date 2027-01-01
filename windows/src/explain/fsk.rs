//! Signals that jump between a few frequencies (FSK): the pages that pagers, smart home radio, tyre
//! sensors and remote controls have in common.

use super::*;

/// A stretch of such a signal.
pub struct Tones<'a> {
    /// the arrow in the channel, from before the stretch until after it
    pub arrow: &'a [C32],
    pub rate: f64,
    /// symbols a second
    pub baud: f64,
    /// the middle between the frequencies, and the distance from there to the outer ones, Hz
    pub middle: f32,
    pub deviation: f32,
    /// middle of each symbol (place in `arrow`), with the bits it stands for
    pub symbols: Vec<(f64, String)>,
}

impl Tones<'_> {
    /// The frequency, averaged over a third of a symbol, in kHz.
    pub fn frequency(&self) -> Vec<f32> {
        // (first from sample to sample: over a longer time the arrow could turn more than half round,
        // and nobody could tell in which direction)
        let f = frequency(self.arrow, self.rate as f32, 1);
        let half = (self.rate / self.baud / 6.0) as usize;
        (0..f.len())
            .map(|i| {
                let near = &f[i.saturating_sub(half)..(i + half + 1).min(f.len())];
                near.iter().sum::<f32>() / near.len() as f32 / 1e3
            })
            .collect()
    }

    /// The moving arrow with the bits beside it. `more`: what is special about this signal.
    pub fn page(&self, part: Option<usize>, more: Vec<String>) -> Page {
        let reach = self.deviation.abs() * 2.0 / 1e3;
        let middle = self.middle / 1e3;
        let marks = self.symbols.iter().map(|(at, s)| ((at / self.rate) as f32, s.clone())).collect();
        let levels = if self.symbols.iter().any(|s| s.1.len() > 1) { "four" } else { "two" };
        let mut curious = vec![
            format!(
                "The frequencies are {:.1} kHz to either side of the middle. The middle is {:.1} kHz beside the frequency that is tuned in.",
                self.deviation.abs() / 1e3,
                middle
            ),
            format!("There are {:.0} symbols a second. The upright lines show where each was read.", self.baud),
        ];
        curious.extend(more);
        Page {
            title: "The frequency jumps",
            part,
            pictures: vec![picture(
                "The arrow, slowed down",
                Drawn::Motion(Motion {
                    // about eight symbols from end to end
                    slow: (self.baud * 7.0 / 8.0) as f32,
                    curves: vec![Curve { marks, ..Curve::of("How fast it turns", "kHz", self.frequency(), middle - reach, middle + reach, POINT) }],
                    ..Motion::new(self.arrow.to_vec(), self.rate)
                }),
            )],
            short: format!(
                "The transmitter jumps between {levels} frequencies. The arrow always has the same length, but it turns faster or \
                 slower, or the other way round. The app measures how fast it turns, and each speed stands for bits."
            ),
            curious,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picture's frequency is right, and changes where the symbol changes.
    #[test]
    fn frequency_in_its_place() {
        let mut phase = 0.0f32;
        let x: Vec<C32> = (0..960)
            .map(|i| {
                phase += std::f32::consts::TAU * if i / 40 % 2 == 0 { 4_000.0 } else { -2_000.0 } / 48_000.0;
                C32::from_polar(1.0, phase)
            })
            .collect();
        let t = Tones { arrow: &x, rate: 48_000.0, baud: 1200.0, middle: 1_000.0, deviation: 3_000.0, symbols: vec![(20.0, "1".into())] };
        let f = t.frequency();
        assert_eq!(f.len(), 960);
        assert!((f[60] + 2.0).abs() < 0.01 && (f[100] - 4.0).abs() < 0.01);
        // in the middle between both at the border
        assert!((f[80] - 1.0).abs() < 0.6, "{}", f[80]);
        assert!(Tones { arrow: &[], ..t }.frequency().is_empty());
    }
}
