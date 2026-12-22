//! Deterministic random numbers and exact integer sampling.
//!
//! No floating point is used, because `ln`, `exp` and friends may differ
//! between platforms.

/// xoshiro256**, seeded directly with 256 bits.
#[derive(Clone)]
pub(crate) struct BattleRng {
    state: [u64; 4],
}

const GOLDEN: u64 = 0x9e37_79b9_7f4a_7c15;

/// The SplitMix64 finaliser, a bijection that spreads every bit.
fn mix(mut word: u64) -> u64 {
    word = (word ^ (word >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    word = (word ^ (word >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    word ^ (word >> 31)
}

/// Fair coin flips are counted one by one up to this many. Above it the count
/// is drawn from the matching normal distribution (standard deviation 64 or
/// more), so that the cost does not grow with the size of the fleet.
const COUNTED_FLIPS: u64 = 1 << 14;

impl BattleRng {
    /// Every state word depends on every seed bit. Using the seed as the state
    /// directly would not do: seeds that differ in one word would then start
    /// with the same numbers.
    pub(crate) fn from_seed(seed: &[u8; 32]) -> Self {
        let mut hash = 0_u64;
        let mut state = [0_u64; 4];
        for _pass in 0..2 {
            for (slot, chunk) in state.iter_mut().zip(seed.chunks_exact(8)) {
                let mut bytes = [0_u8; 8];
                bytes.copy_from_slice(chunk);
                hash = mix(hash.wrapping_add(GOLDEN) ^ u64::from_le_bytes(bytes));
                *slot = hash;
            }
        }
        if state == [0; 4] {
            // The generator's only invalid state.
            state[0] = GOLDEN;
        }
        Self { state }
    }

    #[inline]
    pub(crate) fn next_u64(&mut self) -> u64 {
        let result = self.state[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let temporary = self.state[1] << 17;
        self.state[2] ^= self.state[0];
        self.state[3] ^= self.state[1];
        self.state[1] ^= self.state[2];
        self.state[0] ^= self.state[3];
        self.state[2] ^= temporary;
        self.state[3] = self.state[3].rotate_left(45);
        result
    }

    /// Uniform in `0..bound`. The bias is at most `bound / 2^64`.
    #[inline]
    pub(crate) fn below(&mut self, bound: u64) -> u64 {
        ((u128::from(self.next_u64()) * u128::from(bound)) >> 64) as u64
    }

    /// Heads among `flips` fair coins.
    fn heads(&mut self, flips: u64) -> u64 {
        if flips <= COUNTED_FLIPS {
            let mut heads = 0;
            for _ in 0..flips / 64 {
                heads += u64::from(self.next_u64().count_ones());
            }
            let rest = flips % 64;
            if rest > 0 {
                heads += u64::from((self.next_u64() >> (64 - rest)).count_ones());
            }
            return heads;
        }
        // Standard score from 4,096 coins, smoothed over their step width:
        // `score / (64 * 2^16)` has mean 0 and variance 1.
        let mut coins = 0_i64;
        for _ in 0..64 {
            coins += i64::from(self.next_u64().count_ones());
        }
        let smoothing = (self.next_u64() >> 47) as i64 - 65_536;
        let score = i128::from((2 * coins - 4_096) * 65_536 + smoothing);
        let unit = 64_i128 * 65_536;
        let heads =
            (i128::from(flips) * unit + i128::from(flips.isqrt()) * score).div_euclid(2 * unit);
        heads.clamp(0, i128::from(flips)) as u64
    }

    /// Successes in `trials` independent trials of probability
    /// `numerator / denominator`. Every trial compares a uniform binary
    /// fraction with the probability bit by bit, all trials at once.
    pub(crate) fn binomial(&mut self, trials: u64, numerator: u128, denominator: u128) -> u64 {
        if numerator >= denominator {
            return trials;
        }
        let mut remainder = numerator;
        let mut undecided = trials;
        let mut successes = 0;
        while undecided > 0 && remainder > 0 {
            remainder *= 2;
            let zero_bits = self.heads(undecided);
            if remainder >= denominator {
                remainder -= denominator;
                successes += zero_bits;
                undecided -= zero_bits;
            } else {
                undecided = zero_bits;
            }
        }
        successes
    }

    /// Distribute `trials` over categories with the given weights.
    pub(crate) fn multinomial(&mut self, trials: u64, weights: &[u128]) -> Vec<u64> {
        let mut weight_left: u128 = weights.iter().sum();
        let mut left = trials;
        weights
            .iter()
            .map(|weight| {
                if left == 0 || *weight == 0 {
                    return 0;
                }
                let drawn = self.binomial(left, *weight, weight_left);
                weight_left -= weight;
                left -= drawn;
                drawn
            })
            .collect()
    }

    /// `value * numerator / denominator`, rounded up or down at random so that
    /// the expected result is exact.
    pub(crate) fn scale(&mut self, value: u64, numerator: u64, denominator: u64) -> u64 {
        if numerator == denominator {
            return value;
        }
        let product = u128::from(value) * u128::from(numerator);
        let denominator = u128::from(denominator);
        let whole = (product / denominator) as u64;
        let rest = (product % denominator) as u64;
        whole + u64::from(rest > 0 && self.below(denominator as u64) < rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(tag: u8) -> BattleRng {
        BattleRng::from_seed(&[tag; 32])
    }

    fn mean_and_variance(samples: &[u64]) -> (f64, f64) {
        let n = samples.len() as f64;
        let mean = samples.iter().map(|x| *x as f64).sum::<f64>() / n;
        let variance = samples
            .iter()
            .map(|x| (*x as f64 - mean).powi(2))
            .sum::<f64>()
            / (n - 1.0);
        (mean, variance)
    }

    #[test]
    fn all_seed_bytes_matter_and_replay_is_identical() {
        let mut seed = [0_u8; 32];
        seed[0] = 7;
        let draw = |seed: &[u8; 32]| {
            let mut rng = BattleRng::from_seed(seed);
            (0..16).map(|_| rng.next_u64()).collect::<Vec<_>>()
        };
        let first = draw(&seed);
        assert_eq!(first, draw(&seed));
        for byte in 0..32 {
            let mut other = seed;
            other[byte] ^= 0x80;
            assert_ne!(first, draw(&other), "byte {byte} is ignored");
        }
    }

    /// Seeds that differ in one word once started with identical numbers.
    #[test]
    fn similar_seeds_differ_from_the_first_number() {
        let mut first = std::collections::BTreeSet::new();
        for word in 0..4 {
            for value in 1..=250_u8 {
                let mut seed = [0x5a; 32];
                seed[word * 8] ^= value;
                first.insert(BattleRng::from_seed(&seed).next_u64());
            }
        }
        assert_eq!(first.len(), 1_000);
    }

    #[test]
    fn all_zero_seed_is_live() {
        let mut rng = BattleRng::from_seed(&[0; 32]);
        assert!((0..8).any(|_| rng.next_u64() != 0));
    }

    #[test]
    fn binomial_edges() {
        let mut rng = rng(1);
        assert_eq!(rng.binomial(100, 0, 7), 0);
        assert_eq!(rng.binomial(100, 7, 7), 100);
        assert_eq!(rng.binomial(0, 1, 7), 0);
        for _ in 0..1_000 {
            assert!(rng.binomial(3, 6, 7) <= 3);
        }
    }

    /// Both the counted and the normal branch have the textbook moments.
    #[test]
    fn binomial_mean_and_variance() {
        let mut rng = rng(2);
        for (trials, numerator, denominator) in [
            (1_u64, 1_u128, 3_u128),
            (10, 5, 6),
            (1_000, 1, 1_250),
            (COUNTED_FLIPS, 7, 10),
            (100_000, 7, 10),
            (COUNTED_FLIPS + 1, 1, 2),
            (50_000_000, 1_249, 1_250),
            (1_000_000_000_000, 1, 3),
        ] {
            let runs = if trials > COUNTED_FLIPS {
                2_000
            } else {
                20_000
            };
            let samples: Vec<u64> = (0..runs)
                .map(|_| rng.binomial(trials, numerator, denominator))
                .collect();
            let p = numerator as f64 / denominator as f64;
            let expected = trials as f64 * p;
            let variance = expected * (1.0 - p);
            let (mean, seen) = mean_and_variance(&samples);
            let z = (mean - expected) / (variance / runs as f64).sqrt();
            assert!(z.abs() < 4.5, "{trials} * {p}: mean {mean}, z {z}");
            assert!(
                (seen / variance - 1.0).abs() < 8.0 / (runs as f64).sqrt(),
                "{trials} * {p}: variance {seen}, expected {variance}"
            );
        }
    }

    #[test]
    fn multinomial_hands_out_every_trial() {
        let mut rng = rng(3);
        for trials in [0, 1, 17, 5_000, 9_000_000_000] {
            let parts = rng.multinomial(trials, &[3, 0, 10, 1]);
            assert_eq!(parts.iter().sum::<u64>(), trials);
            assert_eq!(parts[1], 0);
        }
        // A trailing zero weight must not receive the remainder either.
        assert_eq!(rng.multinomial(50, &[2, 0]), vec![50, 0]);
    }

    #[test]
    fn scaling_is_unbiased() {
        let mut rng = rng(4);
        assert_eq!(rng.scale(9, 5, 5), 9);
        let total: u64 = (0..100_000).map(|_| rng.scale(1, 1, 4)).sum();
        assert!((24_000..26_000).contains(&total), "{total}");
    }
}
