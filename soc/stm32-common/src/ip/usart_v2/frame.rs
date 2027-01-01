use super::*;
impl<I: UsartV2Instance> UsartV2<I> {
    pub fn swapped(&self) -> bool {
        self.r(reg::CR2) & bit::CR2_SWAP != 0
    }
    pub fn single_wire(&self) -> bool {
        self.r(reg::CR3) & (bit::CR3_HDSEL | bit::CR3_SCEN) != 0
    }
    fn parity(&self, data: u16) -> u16 {
        let mask = self.data_mask();
        let odd = self.r(reg::CR1) >> 9;
        ((((data & mask).count_ones() ^ odd) & 1) as u16 * (mask + 1)) & self.rx_word_mask()
    }
    fn transform(&self, mut data: u16, invert: u32) -> u16 {
        let mask = self.rx_word_mask();
        let b = self.r(reg::CR2);
        if b & bit::CR2_MSBFIRST != 0 {
            let payload = self.data_mask();
            data = data & !payload | (data & payload).reverse_bits() >> payload.leading_zeros();
        }
        if (b >> 18 ^ b >> invert) & 1 != 0 {
            data ^= mask;
        }
        data & mask
    }
    /// Packed wire slots, earliest slot in bit zero. Byte sinks retain the payload.
    pub fn encode_word(&self, data: u16) -> u16 {
        self.transform((data & self.data_mask()) | self.parity(data), 17)
    }
    pub(super) fn decode_word(&self, data: u16, mut errors: u8) -> (u16, u8) {
        let data = self.transform(data, 16);
        if data & !self.data_mask() != self.parity(data) {
            errors |= 1;
        }
        (data, errors)
    }
    pub(super) fn accept_word(&mut self, data: u16) -> bool {
        let a = self.r(reg::CR1);
        let b = self.r(reg::CR2);
        let mask = if b & bit::CR2_ADDM7 != 0 { 0x7f } else { 15 };
        let address = a & bit::CR1_MME != 0 && a & bit::CR1_WAKE != 0;
        let matched = if address {
            data & ((self.data_mask() + 1) >> 1) != 0 && (u32::from(data) ^ (b >> 24)) & mask == 0
        } else {
            u32::from(data & self.data_mask()) == b >> 24
        };
        if matched {
            self.regs[7] |= bit::ISR_CMF;
            if address {
                self.regs[7] &= !bit::ISR_RWU;
                self.wake_on(0);
            }
        } else if address && data & ((self.data_mask() + 1) >> 1) != 0 {
            self.regs[7] |= bit::ISR_RWU;
        }
        self.regs[7] & bit::ISR_RWU == 0
    }
}

use crate::ip::gpio::{GpioPort, GpioPortInstance};
type Route = (usize, usize, usize, u32);
pub fn route_flow<P: GpioPortInstance, I: UsartV2Instance, const N: usize>(
    ports: &mut [UsartV2<I>; N],
    gpio: &mut [GpioPort<P>],
    cts: &[Route],
    rts: &[Route],
    now: Tick,
    restore: bool,
) -> u16 {
    let selected = |g: &GpioPort<P>, pin: usize, af: u32| {
        g.config(0) >> (pin * 2) & 3 == 2
            && g.config(32 + 4 * (pin / 8) as u32) >> (pin % 8 * 4) & 15 == af
    };
    let mut high = [false; N];
    for &(i, p, n, af) in cts {
        high[i] |= selected(&gpio[p], n, af) && gpio[p].pad_levels() & (1 << n) != 0;
    }
    let mut dirty = 0;
    for (i, u) in ports.iter_mut().enumerate() {
        if restore {
            u.bind_cts(high[i]);
        } else if u.sample_cts(high[i], now) {
            dirty |= 1 << i;
        }
    }
    for &(i, p, n, af) in rts {
        if selected(&gpio[p], n, af) {
            gpio[p].set_af_output(n, ports[i].rts_high());
        }
    }
    dirty
}
