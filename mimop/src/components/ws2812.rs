//! WS2812 chains driven by virtual-time transitions. A reset is observable
//! without scheduling a wakeup, even when simulation skips the whole gap.
use crate::{
    board_io::Framebuffer,
    state::{RestoreState, StateError},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Order {
    Grb,
    Rgb,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Strip {
    width: u16,
    height: u16,
    order: Order,
    hz: u64,
    high: bool,
    since: u64,
    word: u32,
    bits: u8,
    received: usize,
    visible: Vec<u8>,
    pending: Vec<u8>,
    generation: u64,
}

impl Strip {
    pub fn matches(&self, other: &Self) -> bool {
        (self.width, self.height, self.hz, self.order)
            == (other.width, other.height, other.hz, other.order)
    }
    pub fn uses_clock(&self, hz: u64) -> bool {
        self.hz == hz
    }
    pub fn new(width: u16, height: u16, order: Order, hz: u64) -> Result<Self, String> {
        let count = u32::from(width) * u32::from(height);
        if !(1..=1024).contains(&count) || hz < 8_000_000 {
            return Err("WS2812 needs 1 to 1024 pixels and a clock of at least 8 MHz".into());
        }
        let visible = vec![0; count as usize * 3];
        Ok(Self {
            width,
            height,
            order,
            hz,
            high: false,
            since: 0,
            word: 0,
            bits: 0,
            received: 0,
            pending: visible.clone(),
            visible,
            generation: 0,
        })
    }

    /// Move the chain to a time base that starts again at zero, as after a board reset.
    /// The pixels keep their colours.
    pub fn rebase(&mut self, now: u64) {
        if self.reset(now) {
            self.latch();
        }
        self.since = 0;
    }

    fn latch(&mut self) {
        if self.received > 0 {
            self.visible[..self.received].copy_from_slice(&self.pending[..self.received]);
            self.generation = self.generation.wrapping_add(1);
        }
        self.received = 0;
        self.bits = 0;
        self.word = 0;
    }

    fn reset(&self, now: u64) -> bool {
        !self.high && now.saturating_sub(self.since) >= self.hz.div_ceil(20_000)
    }

    pub fn edge(&mut self, now: u64, high: bool) {
        if high == self.high {
            return;
        }
        let ticks = now.saturating_sub(self.since);
        if self.reset(now) {
            self.latch();
        } else if high && u128::from(ticks) * 10_000_000 < 3 * u128::from(self.hz) {
            // WS2812B data sheet: T1L is 450 ns with a tolerance of 150 ns. Between
            // this and the reset time the gap may be long, as pixels wait for the edge.
            self.bits = 0;
            self.word = 0;
        }
        self.since = now;
        self.high = high;
        if high || self.received == self.pending.len() {
            return;
        }
        // Cover the 2/5/3 and 3/3/4 PIO programs at 800 kHz, rounding
        // fractional clock-divider delays outwards to whole system ticks.
        let hz = u128::from(self.hz);
        let one = if (2 * hz / 8_000_000..=(3 * hz).div_ceil(8_000_000))
            .contains(&u128::from(ticks))
        {
            false
        } else if (6 * hz / 8_000_000..=(7 * hz).div_ceil(8_000_000)).contains(&u128::from(ticks)) {
            true
        } else {
            self.bits = 0;
            self.word = 0;
            return;
        };
        self.word = (self.word << 1) | u32::from(one);
        self.bits += 1;
        if self.bits == 24 {
            let [_, a, b, c] = self.word.to_be_bytes();
            let rgb = match self.order {
                Order::Grb => [b, a, c],
                Order::Rgb => [a, b, c],
            };
            self.pending[self.received..self.received + 3].copy_from_slice(&rgb);
            self.received += 3;
            self.bits = 0;
            self.word = 0;
        }
    }

    pub fn frame(&self, now: u64) -> Framebuffer<'_> {
        let show = self.received > 0 && self.reset(now);
        Framebuffer {
            width: self.width,
            height: self.height,
            display_on: true,
            backlight: true,
            frame_counter: self.generation.wrapping_add(u64::from(show)),
            rgb888: if show { &self.pending } else { &self.visible },
        }
    }
}

impl RestoreState for Strip {
    fn validate_restored(&self) -> Result<(), StateError> {
        let count = u32::from(self.width) * u32::from(self.height);
        if !(1..=1024).contains(&count)
            || self.hz < 8_000_000
            || self.visible.len() != count as usize * 3
            || self.pending.len() != self.visible.len()
            || self.received > self.pending.len()
            || !self.received.is_multiple_of(3)
            || self.bits >= 24
            || self.word >> self.bits != 0
            || self.visible[self.received..] != self.pending[self.received..]
        {
            return Err(StateError::InvalidState("invalid WS2812 chain".into()));
        }
        Ok(())
    }
    fn rebuild_caches(&mut self) {}
}
#[cfg(test)]
mod tests {
    use super::*;

    // pico-examples pio/ws2812/ws2812.pio T1=3,T2=3,T3=4 at 800 kHz.
    // pico-sdk pico_status_led/status_led.c sets a 50 us reset delay.
    #[test]
    fn restore_mid_pixel_then_skip_reset_gap() {
        let mut strip = Strip::new(2, 1, Order::Grb, 8_000_000).unwrap();
        let mut t = 0;
        for byte in [0x12u8, 0x34, 0x56, 0x78, 0x9a, 0xbc] {
            for bit in (0..8).rev() {
                strip.edge(t, true);
                if t == 120 {
                    strip = postcard::from_bytes(&postcard::to_allocvec(&strip).unwrap()).unwrap();
                    strip.validate_restored().unwrap();
                }
                strip.edge(t + if byte & (1 << bit) == 0 { 3 } else { 6 }, false);
                t += 10;
            }
        }
        assert_eq!(strip.frame(872).rgb888, [0; 6]);
        assert_eq!(
            strip.frame(873).rgb888,
            [0x34, 0x12, 0x56, 0x9a, 0x78, 0xbc]
        );
        strip.edge(8_000_000, true);
        assert_eq!(
            strip.frame(8_000_000).rgb888,
            [0x34, 0x12, 0x56, 0x9a, 0x78, 0xbc]
        );
    }
    /// Sends one GRB pixel with the given low times, in units of 125 ns.
    fn pixel(strip: &mut Strip, mut t: u64, grb: [u8; 3], low: impl Fn(usize) -> u64) -> u64 {
        for i in 0..24 {
            strip.edge(t, true);
            let one = grb[i / 8] & (0x80 >> (i % 8)) != 0;
            t += if one { 6 } else { 3 };
            strip.edge(t, false);
            t += low(i);
        }
        t
    }

    #[test]
    fn low_time_limits() {
        // 375 ns and a long gap between two bits, each below the reset time.
        for low in [3, 300] {
            let mut strip = Strip::new(1, 1, Order::Grb, 8_000_000).unwrap();
            let end = pixel(&mut strip, 0, [1, 2, 3], |i| if i == 5 { low } else { 4 });
            assert_eq!(strip.frame(end + 400).rgb888, [2, 1, 3], "{low}");
        }
        // 250 ns is too short: the bits before it do not count.
        let mut strip = Strip::new(1, 1, Order::Grb, 8_000_000).unwrap();
        let end = pixel(&mut strip, 0, [1, 2, 3], |i| if i == 5 { 2 } else { 4 });
        assert_eq!(strip.frame(end + 400).rgb888, [0; 3]);
    }

    #[test]
    fn rebase_keeps_pixels_and_receives_the_next_frame() {
        let mut strip = Strip::new(1, 1, Order::Grb, 8_000_000).unwrap();
        let end = pixel(&mut strip, 1_000_000, [1, 2, 3], |_| 4);
        strip.rebase(end + 400);
        assert_eq!(strip.frame(0).rgb888, [2, 1, 3]);
        let end = pixel(&mut strip, 500, [4, 5, 6], |_| 4);
        assert_eq!(strip.frame(end).rgb888, [2, 1, 3]);
        assert_eq!(strip.frame(end + 400).rgb888, [5, 4, 6]);
    }

    #[test]
    fn dimensions_and_invalid_pulses() {
        assert!(Strip::new(32, 32, Order::Rgb, 125_000_000).is_ok());
        assert!(Strip::new(33, 32, Order::Rgb, 125_000_000).is_err());
        assert!(Strip::new(0, 1, Order::Rgb, 125_000_000).is_err());
        let mut strip = Strip::new(1, 1, Order::Rgb, 125_000_000).unwrap();
        for i in 0..24 {
            strip.edge(i * 156, true);
            strip.edge(i * 156 + if i == 1 { 12 } else { 94 }, false);
        }
        assert_eq!(strip.frame(100_000).rgb888, [0; 3]);
    }
}
