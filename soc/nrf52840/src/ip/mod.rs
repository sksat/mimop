pub mod gpio;
pub mod gpiote;
pub mod ppi;
pub mod rtc;
pub mod timer;

use serde::{Deserialize, Serialize};
pub const INTENSET: u32 = 0x304;
pub const INTENCLR: u32 = 0x308;
pub const SHORTS: u32 = 0x200;
pub const EVENTS_COMPARE: u32 = 0x140;
pub const CC: u32 = 0x540;
pub const START: u32 = 0;
pub const STOP: u32 = 4;
pub const CLEAR: u32 = 8;

#[derive(Default, Clone, Copy, Serialize, Deserialize)]
pub struct Events {
    pub flags: u32,
    pub enabled: u32,
}
impl Events {
    pub fn irq(self) -> bool {
        self.flags & self.enabled != 0
    }
    pub fn access(&mut self, offset: u32, bit: Option<u32>, write: Option<u32>) -> Option<u32> {
        match offset {
            INTENSET | INTENCLR => {
                if let Some(v) = write {
                    if offset == INTENSET {
                        self.enabled |= v
                    } else {
                        self.enabled &= !v
                    }
                }
                Some(self.enabled)
            }
            _ => {
                let mask = 1 << bit?;
                if let Some(v) = write {
                    if v & 1 == 0 {
                        self.flags &= !mask
                    } else {
                        self.flags |= mask
                    }
                }
                Some(u32::from(self.flags & mask != 0))
            }
        }
    }
}

/// Eighths of HCLK ticks make both clock ratios integral.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phase(u64);
impl Phase {
    pub fn advance(&mut self, ticks: u64, period: u64) -> u64 {
        let total = u128::from(ticks) * 8 + u128::from(self.0);
        self.0 = (total % u128::from(period)) as u64;
        (total / u128::from(period)) as u64
    }
    pub fn until(self, steps: u64, period: u64) -> u64 {
        (steps * period - self.0).div_ceil(8)
    }
}
pub fn distance(counter: u32, target: u32, mask: u32) -> u64 {
    u64::from(target.wrapping_sub(counter).wrapping_sub(1) & mask) + 1
}
pub fn index(offset: u32, base: u32, count: usize) -> Option<usize> {
    let i = (offset.checked_sub(base)? / 4) as usize;
    (i < count && offset.is_multiple_of(4)).then_some(i)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    proptest! {
        #[test]
        fn split(a in 0..1_000_000_000_000u64, b in 0..1_000_000_000_000u64, div in 0..16u32) {
            for period in [15625, 32 << div] {
                let mut one = Phase::default();
                let mut two = one;
                let n = one.advance(a + b, period);
                prop_assert_eq!(n, two.advance(a, period) + two.advance(b, period));
                prop_assert_eq!(one, two);
                let expected = if period == 15625 {
                    (a + b) * 32768 / 64_000_000
                } else {
                    (a + b) / (4 << div)
                };
                prop_assert_eq!(n, expected);
            }
        }
    }
    #[test]
    fn long_run() {
        let mut phase = Phase::default();
        assert_eq!(
            (0..86400)
                .map(|_| phase.advance(64_000_000, 15625))
                .sum::<u64>(),
            86400 * 32768
        );
    }
}

pub mod master;
pub mod serial;
pub mod uart;
