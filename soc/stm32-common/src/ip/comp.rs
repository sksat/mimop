//! Comparator feedback follows the falling threshold in RM0351 figure 157.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Pair {
    pub csr: [u32; 2],
    high: [bool; 2],
    pub value: u32,
    pub pads: [Option<u32>; 5],
}
impl Pair {
    pub fn sample(&mut self, i: usize, pos: u32, neg: u32, hyst: u32, polarity: bool) -> bool {
        self.high[i] = self.csr[i] & 1 != 0
            && if self.high[i] {
                pos + hyst >= neg
            } else {
                pos > neg
            };
        self.csr[i] & 1 != 0 && self.high[i] != polarity
    }
    pub fn read(&self, i: usize) -> u32 {
        self.csr[i] | ((self.value >> i) & 1) << 30
    }
    pub fn write(&mut self, i: usize, v: u32, lanes: u32, mask: u32) {
        if self.csr[i] >> 31 == 0 {
            self.csr[i] = super::merge(self.csr[i], v, lanes, mask);
        }
    }
    pub fn valid(&self) -> bool {
        self.value < 4 && self.pads.iter().flatten().all(|v| *v <= 3300)
    }
}

/// Non-inverting amplifier referred to the negative input bias, limited by VDDA.
pub fn amplify(input: u32, bias: u32, gain: u32) -> u32 {
    (i64::from(input) * i64::from(gain) - i64::from(bias) * i64::from(gain - 1)).clamp(0, 3300)
        as u32
}
