//! Tune by ear: the song that's playing, two ways, a few times over. The one that sounds better decides where the curve
//! goes next. Both are as loud as each other, and which one is which changes, so only the sound counts.

use crate::eq::{BANDS, Gains, MOST};

/// What each question is about: bass, body, voices, air.
const ABOUT: [Gains; 4] = [
    [1.0, 1.0, 0.8, 0.3, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 0.4, 1.0, 0.8, 0.3, 0.0, 0.0, 0.0, 0.0],
    [0.0, 0.0, 0.0, 0.0, 0.1, 0.6, 1.0, 0.8, 0.2, 0.0],
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.1, 0.5, 1.0, 1.0],
];
/// Which of them is asked in each round, and how far apart the two are from the middle, in dB: far at first, then closer.
const ROUNDS: [(usize, f32); 8] = [(0, 4.0), (3, 3.5), (2, 3.0), (1, 3.0), (0, 2.0), (3, 2.0), (2, 1.5), (1, 1.5)];
pub const MANY: usize = ROUNDS.len();

pub struct Ear {
    pub round: usize,
    gains: Gains,
    /// Whether the second is the one with more, a bit for each round
    turned: u32,
    pub second: bool,
}

impl Ear {
    pub fn new(turned: u32) -> Self {
        Self { round: 0, gains: [0.0; 10], turned, second: false }
    }

    fn with(&self, by: f32) -> Gains {
        let (about, _) = ROUNDS[self.round];
        std::array::from_fn(|i| self.gains[i] + ABOUT[about][i] * by)
    }

    fn sign(&self, second: bool) -> f32 {
        if (self.turned >> self.round & 1 == 1) == second { 1.0 } else { -1.0 }
    }

    /// The one being heard.
    pub fn heard(&self) -> Gains {
        self.with(self.sign(self.second) * ROUNDS[self.round].1)
    }

    /// The better one, None when there's no difference. The curve, once every round is through.
    pub fn choose(&mut self, second: Option<bool>) -> Option<Gains> {
        if let Some(second) = second {
            // what's right lies somewhere between the two: halfway, and the next round asks closer around it
            self.gains = self.with(self.sign(second) * ROUNDS[self.round].1 / 2.0);
        }
        self.round += 1;
        self.second = false;
        (self.round == MANY).then(|| {
            // a curve that only turns everything up or down says nothing
            let middle = self.gains.iter().sum::<f32>() / BANDS.len() as f32;
            self.gains.map(|g| ((g - middle) * 2.0).round().clamp(-MOST * 2.0, MOST * 2.0) / 2.0)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Somebody who always takes the one closer to `likes`.
    fn tuned(likes: Gains, turned: u32) -> Gains {
        let far = |g: Gains| g.iter().zip(likes).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
        let mut e = Ear::new(turned);
        loop {
            let first = far(e.heard());
            e.second = true;
            let second = far(e.heard());
            let better = ((first - second).abs() > 1e-3).then_some(second < first);
            if let Some(g) = e.choose(better) {
                return g;
            }
        }
    }

    #[test]
    fn it_ends_up_near_what_somebody_likes() {
        let bass = [4.0, 4.0, 3.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
        let bright = [-3.0, -3.0, -2.0, 0.0, 0.0, 0.0, 0.0, 1.0, 3.0, 3.0];
        for turned in [0, 0b10110101, 255] {
            let g = tuned(bass, turned);
            assert!(g[0] > g[5] + 2.0 && g[0] > g[9] + 2.0, "{g:?}");
            let g = tuned(bright, turned);
            assert!(g[9] > g[4] + 1.5 && g[0] < g[4] - 1.5, "{g:?}");
        }
        assert_eq!(tuned(bass, 0), tuned(bass, 0b01011010), "which one is which makes no difference");
    }

    #[test]
    fn no_difference_changes_nothing() {
        let mut e = Ear::new(3);
        for _ in 1..MANY {
            assert!(e.choose(None).is_none());
        }
        assert_eq!(e.choose(None), Some([0.0; 10]));
    }
}
