//! Named deterministic random streams.
use std::collections::BTreeMap;

fn splitmix(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
    })
}
#[derive(Clone, Debug)]
pub struct Rng {
    state: [u64; 4],
}
impl Rng {
    pub fn new(seed: u64, name: &str) -> Self {
        let mut state = seed ^ fnv1a(name.as_bytes());
        Self {
            state: std::array::from_fn(|_| splitmix(&mut state)),
        }
    }
    pub fn next_u64(&mut self) -> u64 {
        let s = &mut self.state;
        let result = s[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }
    pub fn int(&mut self, lo: i64, hi: i64) -> Result<i64, String> {
        if lo > hi {
            return Err("empty integer range".into());
        }
        let width = (i128::from(hi) - i128::from(lo) + 1) as u128;
        if width == 1u128 << 64 {
            return Ok(self.next_u64() as i64);
        }
        let width = width as u64;
        let threshold = width.wrapping_neg() % width;
        loop {
            let x = self.next_u64();
            if x >= threshold {
                return Ok((i128::from(lo) + i128::from(x % width)) as i64);
            }
        }
    }
    pub fn float(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }
    pub fn bool(&mut self, p: f64) -> Result<bool, String> {
        if !p.is_finite() || !(0.0..=1.0).contains(&p) {
            return Err("probability must be in [0, 1]".into());
        }
        Ok(self.float() < p)
    }
}
#[derive(Default)]
pub struct Streams {
    names: BTreeMap<String, ()>,
}
impl Streams {
    pub fn claim(&mut self, seed: u64, name: &str) -> Result<Rng, String> {
        if self.names.insert(name.into(), ()).is_some() {
            return Err(format!("duplicate RNG stream: {name}"));
        }
        Ok(Rng::new(seed, name))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn named_streams_are_independent_and_unique() {
        let mut names = Streams::default();
        let mut a = names.claim(7, "a").unwrap();
        let mut b = names.claim(7, "b").unwrap();
        assert_ne!(a.next_u64(), b.next_u64());
        assert!(names.claim(7, "a").is_err());
        let mut a2 = Rng::new(7, "a");
        assert_eq!(a2.next_u64(), Rng::new(7, "a").next_u64());
    }
    #[test]
    fn golden_xoshiro_vectors() {
        let mut rng = Rng::new(7, "bounce");
        assert_eq!(
            [
                rng.next_u64(),
                rng.next_u64(),
                rng.next_u64(),
                rng.next_u64()
            ],
            [
                0x3e1681bbc469e5d1,
                0xa0f25f8094a24593,
                0xfa3f122a6fa58403,
                0xe02455fcdce26fc5
            ]
        );
    }
    #[test]
    fn scenario_seed_golden_vectors() {
        for (seed, expected) in [
            (
                0,
                [
                    0x81c743c4c716e7a0,
                    0xe8c476408cbc0a40,
                    0xf516f6a60125b52b,
                    0x7290446d1dd60963,
                ],
            ),
            (
                42,
                [
                    0xf90436789f3b6831,
                    0x802991e23f5f9137,
                    0xe98af264556c2a7c,
                    0xa34b39e9aec934e5,
                ],
            ),
        ] {
            let mut rng = Rng::new(seed, "bounce");
            assert_eq!(std::array::from_fn::<_, 4, _>(|_| rng.next_u64()), expected);
        }
    }
}
