//! WS2812 chains driven by virtual-time transitions. A reset is observable
//! without scheduling a wakeup, even when simulation skips the whole gap.
use crate::{
    board_io::Framebuffer,
    state::{RestoreState, StateError},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    #[default]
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

    /// Without power the pixels are dark and forget what they received.
    fn lose_power(&mut self, now: u64, high: bool) {
        if self.received > 0 || self.visible.iter().any(|&v| v != 0) {
            self.generation = self.generation.wrapping_add(1);
        }
        self.visible.fill(0);
        self.pending.fill(0);
        (self.received, self.bits, self.word) = (0, 0, 0);
        if high != self.high {
            (self.since, self.high) = (now, high);
        }
    }
}

/// The addressable LEDs of a board definition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelConfig {
    pub data: u8,
    /// A pin that supplies the LEDs while it is high.
    pub power: Option<u8>,
    pub width: u16,
    pub height: u16,
    pub order: Order,
}

/// A chain and the pins that it is soldered or wired to.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Chain {
    data: u8,
    power: Option<u8>,
    powered: bool,
    strip: Strip,
}

impl Chain {
    fn take(&mut self, now: u64, powered: bool, high: bool) {
        self.powered = powered;
        if powered {
            self.strip.edge(now, high);
        } else {
            self.strip.lose_power(now, high);
        }
    }
}

/// The chains that a SoC drives: the LEDs of the board itself and one that the user wired.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Strips {
    board: Option<Box<Chain>>,
    wired: Option<Box<Chain>>,
}

impl Strips {
    fn chains(&self) -> impl Iterator<Item = &Chain> {
        [&self.board, &self.wired]
            .into_iter()
            .flatten()
            .map(|c| &**c)
    }
    fn chains_mut(&mut self) -> impl Iterator<Item = &mut Chain> {
        [&mut self.board, &mut self.wired]
            .into_iter()
            .flatten()
            .map(|c| &mut **c)
    }
    /// The pins whose edges matter. Every window of the SoC asks, and most boards have none.
    #[inline(always)]
    pub fn pins(&self) -> impl Iterator<Item = u8> + use<> {
        let mut pins = if self.is_empty() { 0 } else { self.pin_mask() };
        std::iter::from_fn(move || {
            let pin = (pins != 0).then(|| pins.trailing_zeros() as u8);
            pins &= pins.wrapping_sub(1);
            pin
        })
    }
    #[inline(never)]
    fn pin_mask(&self) -> u64 {
        self.chains()
            .flat_map(|c| [Some(c.data), c.power])
            .flatten()
            .fold(0, |mask, pin| mask | 1 << pin)
    }
    #[inline(always)]
    pub fn is_empty(&self) -> bool {
        self.board.is_none() && self.wired.is_none()
    }

    /// Solders the LEDs of the board, if it has any.
    pub fn set_board(&mut self, config: Option<PixelConfig>, hz: u64) {
        self.board = config.map(|c| {
            Box::new(Chain {
                data: c.data,
                power: c.power,
                powered: c.power.is_none(),
                strip: Strip::new(c.width, c.height, c.order, hz).expect("checked definition"),
            })
        });
    }
    /// Wires a chain. A restored state already has it.
    pub fn attach(&mut self, data: u8, strip: Strip) -> Result<(), String> {
        if let Some(old) = &self.wired {
            return if old.data == data && old.strip.matches(&strip) {
                Ok(())
            } else {
                Err("WS2812 wiring differs from saved state".into())
            };
        }
        self.wired = Some(Box::new(Chain {
            data,
            power: None,
            powered: true,
            strip,
        }));
        Ok(())
    }

    /// Takes the levels of all pins after a change.
    #[inline(never)]
    pub fn sample(&mut self, now: u64, levels: u64) {
        for chain in self.chains_mut() {
            let powered = chain.power.is_none_or(|pin| levels >> pin & 1 != 0);
            chain.take(now, powered, levels >> chain.data & 1 != 0);
        }
    }
    /// Takes the level of one pin, for a SoC that reports each pin on its own.
    pub fn edge(&mut self, now: u64, pin: u8, high: bool) {
        for chain in self.chains_mut() {
            if chain.power == Some(pin) {
                chain.take(now, high, chain.strip.high);
            } else if chain.data == pin {
                chain.take(now, chain.powered, high);
            }
        }
    }
    /// See [`Strip::rebase`].
    pub fn rebase(&mut self, now: u64) {
        for chain in self.chains_mut() {
            chain.strip.rebase(now);
        }
    }

    pub fn frame(&self, now: u64) -> Option<Framebuffer<'_>> {
        Some(self.wired.as_ref()?.strip.frame(now))
    }
    pub fn board_frame(&self, now: u64) -> Option<Framebuffer<'_>> {
        Some(self.board.as_ref()?.strip.frame(now))
    }

    /// Whether a restored state has the same LEDs on the board.
    pub fn same_board(&self, other: &Self) -> bool {
        match (&self.board, &other.board) {
            (Some(a), Some(b)) => {
                (a.data, a.power) == (b.data, b.power) && a.strip.matches(&b.strip)
            }
            (a, b) => a.is_none() && b.is_none(),
        }
    }

    /// Checks a restored state against a chip with this clock and number of pins.
    pub fn validate(&self, hz: u64, pins: u8) -> Result<(), StateError> {
        for chain in self.chains() {
            if chain.data >= pins
                || chain.power.is_some_and(|pin| pin >= pins)
                || !chain.strip.uses_clock(hz)
            {
                return Err(StateError::InvalidState("invalid WS2812 wiring".into()));
            }
            chain.strip.validate_restored()?;
        }
        Ok(())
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
    fn the_power_pin_darkens_the_leds_of_the_board() {
        const ON: u64 = 1 << 11;
        const DATA: u64 = 1 << 12;
        let mut strips = Strips::default();
        let config = PixelConfig {
            data: 12,
            power: Some(11),
            width: 1,
            height: 1,
            order: Order::Grb,
        };
        strips.set_board(Some(config), 8_000_000);
        let send = |strips: &mut Strips, mut t: u64, power: u64| {
            for i in 0..24 {
                strips.sample(t, power | DATA);
                t += if i < 8 { 6 } else { 3 };
                strips.sample(t, power);
                t += 4;
            }
            t + 400
        };
        let t = send(&mut strips, 0, 0);
        assert_eq!(strips.board_frame(t).unwrap().rgb888, [0; 3]);
        strips.sample(t, ON);
        let t = send(&mut strips, t + 10, ON);
        assert_eq!(strips.board_frame(t).unwrap().rgb888, [0, 255, 0]);
        strips.sample(t, 0);
        assert_eq!(strips.board_frame(t).unwrap().rgb888, [0; 3]);
        strips.sample(t + 1000, ON);
        assert_eq!(strips.board_frame(t + 1000).unwrap().rgb888, [0; 3]);
        assert!(strips.frame(0).is_none());
    }

    #[test]
    fn a_pin_by_pin_report_gives_the_same_colours() {
        let config = PixelConfig {
            data: 3,
            power: Some(2),
            width: 1,
            height: 1,
            order: Order::Rgb,
        };
        let mut strips = Strips::default();
        strips.set_board(Some(config), 8_000_000);
        let mut t = 0;
        // No power, then power, then a power cut after the pixel.
        for (power, colour) in [(false, [0; 3]), (true, [255; 3])] {
            strips.edge(t, 2, power);
            for _ in 0..24 {
                strips.edge(t + 4, 3, true);
                t += 10;
                strips.edge(t, 3, false);
            }
            t += 400;
            assert_eq!(strips.board_frame(t).unwrap().rgb888, colour);
        }
        strips.edge(t, 2, false);
        assert_eq!(strips.board_frame(t).unwrap().rgb888, [0; 3]);
    }

    #[test]
    fn a_state_of_another_board_is_different() {
        let config = PixelConfig {
            data: 3,
            power: None,
            width: 1,
            height: 1,
            order: Order::Grb,
        };
        let board = |c: Option<PixelConfig>| {
            let mut strips = Strips::default();
            strips.set_board(c, 8_000_000);
            strips
        };
        let this = board(Some(config));
        assert!(this.same_board(&board(Some(config))));
        assert!(board(None).same_board(&board(None)));
        for other in [
            None,
            Some(PixelConfig { data: 4, ..config }),
            Some(PixelConfig {
                power: Some(1),
                ..config
            }),
            Some(PixelConfig { width: 2, ..config }),
        ] {
            assert!(!this.same_board(&board(other)), "{other:?}");
        }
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
