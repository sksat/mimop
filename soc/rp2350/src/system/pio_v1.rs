use super::*;
use mimop_rp_common::pio::link;

pub(super) const PUTGET: std::ops::Range<u32> = 0x128..0x168;

impl Peripherals {
    fn blocks(&self) -> [&PioBlock; 3] {
        [&self.pio0, &self.pio1, &self.pio2]
    }
    pub(super) fn pio_blocks_mut(&mut self) -> [&mut PioBlock; 3] {
        [&mut self.pio0, &mut self.pio1, &mut self.pio2]
    }
    pub(super) fn relocated(&self) -> bool {
        self.pio0.gpiobase() | self.pio1.gpiobase() | self.pio2.gpiobase() != 0
    }

    #[cold]
    fn shifted_inputs(&self, lo: u32, hi: &GpioState) -> [u32; 3] {
        let pins = u64::from(lo) | (u64::from(gpio_pin_level_lo_of(hi)) << 32);
        self.blocks().map(|b| (pins >> b.gpiobase()) as u32)
    }

    fn dreq_masks(&self) -> [u8; 3] {
        self.blocks().map(PioBlock::dreq_mask)
    }

    // DMA precedes PIO, so a rising DREQ wakes the next slot.
    #[inline]
    pub(super) fn step_pio(
        &mut self,
        tick: Tick,
        lo: &GpioState,
        hi: &GpioState,
        relocated: bool,
        idle_dma: bool,
    ) -> bool {
        let pins = gpio_pin_level_lo_of(lo);
        let pins = if relocated {
            self.shifted_inputs(pins, hi)
        } else {
            [pins; 3]
        };
        let before = if idle_dma { self.dreq_masks() } else { [0; 3] };
        link::step_due_linked(self.pio_blocks_mut(), tick, pins);
        idle_dma
            && self
                .dreq_masks()
                .into_iter()
                .zip(before)
                .any(|(new, old)| new & !old != 0)
    }
}

impl QuietGpioResolve {
    #[cold]
    pub(super) fn settle_shifted(&self, p: &Peripherals, lo: &mut GpioState, hi: &mut GpioState) {
        let mut out = u64::from(self.base_out) | (u64::from(self.hi_out) << 32);
        let mut oe = u64::from(self.base_oe) | (u64::from(self.hi_oe) << 32);
        for (b, func) in p
            .blocks()
            .into_iter()
            .zip([FUNCSEL_PIO0, FUNCSEL_PIO1, FUNCSEL_PIO2])
        {
            let mask = p.io_bank0.func_mask(func);
            out |= (u64::from(b.gpio_out()) << b.gpiobase()) & mask;
            oe |= (u64::from(b.gpio_oe()) << b.gpiobase()) & mask;
        }
        lo.set_out(out as u32);
        lo.set_oe(oe as u32);
        hi.set_out((out >> 32) as u32);
        hi.set_oe((oe >> 32) as u32);
    }
}
