use super::*;
use mimop_rp_common::pio::link;

/// Properties of the three blocks that change only on register writes, resets
/// and restores, kept together so that an unused PIO costs one test.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PioConfig(u8);

impl PioConfig {
    const RELOCATED: u8 = 1;
    const IRQ_ENABLED: u8 = 2;
}

impl Peripherals {
    pub(crate) fn refresh_isolation(&mut self) {
        let a = &self.sysctrl.rom.accessctrl;
        let ns = [0x4c, 0x50, 0x54].map(|off| a.read(off) & 2 != 0);
        let hidden = !self.gpio_ns_mask() & ((1 << 48) - 1);
        for (i, b) in self.pio_blocks_mut().into_iter().enumerate() {
            b.set_isolation(
                if ns[i] { hidden } else { 0 },
                [ns[i] != ns[(i + 2) % 3], ns[i] != ns[(i + 1) % 3]],
            );
        }
        self.refresh_pio_config();
    }

    fn derive_pio_config(&self) -> PioConfig {
        let mut flags = 0;
        for b in self.blocks() {
            if b.gpiobase() != 0 || b.filtered_inputs() {
                flags |= PioConfig::RELOCATED;
            }
            if b.has_irq_enabled() {
                flags |= PioConfig::IRQ_ENABLED;
            }
        }
        PioConfig(flags)
    }

    pub(super) fn refresh_pio_config(&mut self) {
        self.pio_config = self.derive_pio_config();
    }

    #[inline(always)]
    fn pio_config(&self, mask: u8) -> bool {
        debug_assert_eq!(self.pio_config, self.derive_pio_config());
        self.pio_config.0 & mask != 0
    }

    #[inline(always)]
    pub(super) fn relocated(&self) -> bool {
        self.pio_config(PioConfig::RELOCATED)
    }

    #[inline(always)]
    pub(super) fn pio_irq_enabled(&self) -> bool {
        self.pio_config(PioConfig::IRQ_ENABLED)
    }

    fn blocks(&self) -> [&PioBlock; 3] {
        [&self.pio0, &self.pio1, &self.pio2]
    }
    pub(super) fn pio_blocks_mut(&mut self) -> [&mut PioBlock; 3] {
        [&mut self.pio0, &mut self.pio1, &mut self.pio2]
    }
    #[cold]
    pub(super) fn sample_forced_pins(&mut self, index: usize) {
        let pins = pad_levels(self);
        let block = &mut self.pio_blocks_mut()[index];
        block.sample_forced_pins(block.pin_window(pins));
    }

    #[cold]
    #[inline(never)]
    fn step_shifted(&mut self, tick: Tick, lo: u32, hi: &GpioState, idle_dma: bool) -> bool {
        let pins = u64::from(lo) | (u64::from(gpio_pin_level_lo_of(hi)) << 32);
        let pins = self.io_bank0.inputs(pins);
        let pins = self.blocks().map(|b| b.pin_window(pins));
        if idle_dma {
            link::step_due_linked_with_dreq(self.pio_blocks_mut(), tick, pins)
        } else {
            link::step_due_linked(self.pio_blocks_mut(), tick, pins);
            false
        }
    }

    // DMA precedes PIO, so a rising DREQ wakes the next slot.
    #[inline(always)]
    pub(super) fn step_pio(
        &mut self,
        tick: Tick,
        lo: &GpioState,
        hi: &GpioState,
        relocated: bool,
        idle_dma: bool,
    ) -> bool {
        let pins = gpio_pin_level_lo_of(lo);
        if relocated {
            self.step_shifted(tick, pins, hi, idle_dma)
        } else if idle_dma {
            link::step_shared::<true>(self.pio_blocks_mut(), tick, pins)
        } else {
            link::step_shared::<false>(self.pio_blocks_mut(), tick, pins)
        }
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

impl Peripherals {
    #[inline(never)]
    pub(super) fn pio_irq_lines(&self) -> u8 {
        use mimop_rp_common::pio::RP2350_PIO_MAP as MAP;
        let mut lines = 0;
        for (i, b) in self.blocks().into_iter().enumerate() {
            if b.has_irq_enabled() {
                let irq0 = u8::from(b.read_reg(MAP.irq0_ints) != 0);
                let irq1 = u8::from(b.read_reg(MAP.irq1_ints) != 0);
                lines |= (irq0 | (irq1 << 1)) << (2 * i);
            }
        }
        lines
    }
}

impl Rp2350System {
    #[inline(never)]
    pub(super) fn settle_pio_irqs(&mut self) {
        const PIO0_IRQ_0: u8 = 15;
        let mut lines = self.periph.pio_irq_lines();
        while lines != 0 {
            self.pend_level_irq(PIO0_IRQ_0 + lines.trailing_zeros() as u8);
            lines &= lines - 1;
        }
    }
}
