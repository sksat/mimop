use super::*;
use mimop_cortex_m::v7m::{
    bus::V7mBus,
    elf::{ElfError, ElfTarget},
};

impl PollBus for Stm32h743Bus {
    type Chip = crate::chip::Stm32h743;
    #[inline(always)]
    fn peek(&self, address: u32, width: usize) -> Option<u32> {
        if width == 4
            && !self.flash_if.attention()
            && let Some(word) = self.flash_word(address)
        {
            return Some(word);
        }
        if !(1..=4).contains(&width) {
            return None;
        }
        let Some((i, index)) = m::window(address, width as u32) else {
            return self.peek_external(address, width);
        };
        if i == 0 && !self.flash_if.readable(index, width) {
            return None;
        }
        Some(read_bytes(&self.memory[i], index, width))
    }

    fn is_poll_register(&self, address: u32, width: AccessWidth) -> bool {
        self.poll_hint::<true>(address, width)
    }

    fn poll_value(&self, address: u32, width: AccessWidth, now: Tick) -> Option<(u32, Tick)> {
        if !self.is_poll_register(address, width) {
            return None;
        }
        let (_, lanes) = access_lanes(address, width);
        let offset = address & 0x3fc;
        let (word, end) = match self.check(address, width).ok()? {
            // RM0433 §25.4. ADCAL clears at the calibration deadline.
            Target::Adc(_) if width == AccessWidth::Word => {
                (self.peek_adc(address, 4, now)?, self.next_event()?)
            }
            // RM0433 IWDG_SR. Update flags clear on scheduled LSI edges.
            Target::Iwdg => (self.iwdg.read(offset), Tick(self.iwdg.deadline()?)),
            Target::Dma(i) if self.rcc.dma_clocks() & (1 << i) != 0 => {
                // Ready DMA1/2 requests drain synchronously. While the CPU only
                // reads status, only a new peripheral event can change LISR/HISR.
                (self.dma[i].read(offset), self.next_event()?)
            }
            // During a read-only loop MDIO, reset and descriptor state can
            // change only at a scheduled MAC or DMA event.
            Target::Eth(off) if self.eth.enabled() => (
                self.eth.poll_value(off)?,
                self.next_event().unwrap_or(Tick(u64::MAX)),
            ),
            Target::Flash => (
                self.flash_if.read(offset)?,
                self.flash_if.next().unwrap_or(Tick(u64::MAX)),
            ),
            Target::Rcc => (self.rcc.read(offset)?, Tick(u64::MAX)),
            Target::Pwr => (self.pwr.read(offset)?, Tick(u64::MAX)),
            Target::Spi(id) if self.rcc.link_enabled(id.gate()) => {
                let spi = &self.links.spi[id.index()];
                (
                    spi.peek(offset)?,
                    spi.next_event().unwrap_or(Tick(u64::MAX)),
                )
            }
            Target::I2c(id) if self.rcc.link_enabled(id.gate()) => {
                let i = &self.links.i2c[id.index()];
                (i.isr(), i.next_event().unwrap_or(Tick(u64::MAX)))
            }
            Target::Usart(id) if self.rcc.usart_enabled(id) => {
                let u = self.usart(id);
                (u.peek(offset)?, u.next_event().unwrap_or(Tick(u64::MAX)))
            }
            _ => return None,
        };
        // Any earlier DMA-producing event can invalidate a peripheral poll.
        let end = if self.rcc.dma_clocks() != 0 || self.rcc.bdma_enabled() {
            self.next_event().map_or(end, |t| end.min(t))
        } else {
            end
        };
        (now < end).then_some(((word & lanes) >> ((address & 3) * 8), end))
    }

    fn next_event(&self) -> Option<Tick> {
        self.next_event()
    }
}

impl V7mBus for Stm32h743Bus {
    // Consuming data registers are never probed.
    fn poll_hint<const FLASH: bool>(&self, address: u32, width: AccessWidth) -> bool {
        let base = address & !0x3ff;
        FLASH && matches!(address & !3, 0x5200_2010 | 0x5200_2110)
            || matches!(
                address & !3,
                0x4002_2008
                    | 0x4002_2108
                    | 0x5802_6008
                    | 0x5800_480c
                    | m::RCC_BASE
                    | 0x5802_4410
                    | 0x5802_4804
                    | 0x5802_4818
            )
            || match address & 0x3fc {
                0 | 4 => width == AccessWidth::Word && matches!(base, m::DMA1_BASE | m::DMA2_BASE),
                crate::spi::reg::SR => matches!(Block::lookup(base), Block::Spi(_)),
                crate::i2c::reg::ISR => matches!(Block::lookup(base), Block::I2c(_)),
                usart::reg::ISR => matches!(Block::lookup(base), Block::Usart(_)),
                _ => false,
            }
            || matches!(address & !3, 0x4002_8200 | 0x4002_9000 | 0x4002_900c)
    }

    fn exact_cache(&self) -> bool {
        self.caches.is_some()
    }
    fn cache_access(
        &mut self,
        scs: &crate::scs::Scs,
        a: u32,
        w: AccessWidth,
        store: Option<u32>,
        instruction: bool,
    ) -> Option<u32> {
        self.cached(scs, a, w, store, instruction)
    }
    fn cache_maintenance(&mut self, op: u32, v: u32) {
        self.maintain(op, v);
    }
    fn cpu_load<const FLASH: bool>(
        &mut self,
        address: u32,
        width: AccessWidth,
    ) -> Result<u32, BusError> {
        self.read_impl::<FLASH>(address, width)
    }
    fn cpu_store(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        self.write_impl::<true>(address, width, value)
    }
    fn cpu_fetch<const FLASH: bool>(&self, a: u32) -> Option<u16> {
        if FLASH {
            return self.fetch16_fast(&(), a);
        }
        if a & 1 != 0 {
            return None;
        }
        let (i, index) = m::window(a, 2)?;
        if i != 0 && !self.ram_checks.is_empty() {
            return None;
        }
        Some(read_bytes(&self.memory[i], index, 2) as u16)
    }
    const TIMED_FLASH: bool = true;
    fn ignored_load(&self, address: u32, width: AccessWidth) -> u32 {
        let n = mimop::bus::width_bytes(width);
        match m::window(address, n) {
            Some((0, index)) => read_bytes(&self.memory[0], index, n as usize),
            _ => 0,
        }
    }
    fn flash_attention(&self) -> bool {
        // Both flash and FMC use the timed instruction retirement path.
        self.flash_if.attention() || self.fmc.read(0).unwrap() >> 31 != 0
    }

    const FLASH_BASE: u32 = m::FLASH_BASE;
    const FLASH_SIZE: u32 = m::FLASH_SIZE;
    const SRAM_BASE: u32 = m::DTCM_BASE;
    const SRAM_SIZE: u32 = 128 * 1024;
    const PRIMARY_SRAM_BANK: usize = m::DTCM;
    fn sram_span(address: u32, bytes: u32) -> Option<(usize, usize)> {
        // Stacks usually live in DTCM, so resolve it before the map lookup.
        if let Some(offset) = Self::sram_offset(address, bytes) {
            return Some((Self::PRIMARY_SRAM_BANK, offset));
        }
        m::window(address, bytes).filter(|&(i, _)| i == m::AXI_SRAM)
    }
    fn sram_bank_mut(&mut self, window: usize) -> Option<&mut [u8]> {
        if !self.ram_checks.is_empty() {
            return None;
        }
        if self.caches.is_some() && window != m::DTCM {
            return None;
        }
        Some(&mut self.memory[window])
    }
    const FLASH_STORE_BASE: u32 = m::FLASH_BASE;
    const FLASH_STORE_SIZE: u32 = m::FLASH_SIZE;
    const FLASH_STORE_MMIO: bool = true;
    const BIT_BAND: bool = false;
    const BOOT_VECTOR_BASE: u32 = m::FLASH_BASE;
    fn ordinary_memory(address: u32) -> bool {
        address < 0x4000_0000 && m::window(address, 1).is_some()
    }

    fn normal_memory(address: u32, n: u32) -> bool {
        m::window(address, n).is_some()
            || (0x6000_0000..0x8000_0000).contains(&address) && n <= 0x8000_0000 - address
    }

    fn set_now(&mut self, now: Tick) {
        // A timed RAM access observes every beat through the instruction start.
        if self.next_event().is_none_or(|due| due > now) {
            self.now = now;
        } else if self
            .adc_batch_end(Tick(u64::MAX))
            .is_some_and(|end| now < end)
        {
            self.drain_circular_before(Tick(now.0 + 1));
            self.now = now;
        } else {
            self.sync(now);
        }
    }
    type ReadMark = ();
    fn read_mark(&self) {}
    fn read_needs_boundary(&self, _: (), address: u32) -> bool {
        // I2C RXDR and USART RDR share offset 0x24.
        self.lines_dirty || matches!(address & 0x3fc, usart::reg::RDR | crate::spi::reg::RXDR)
    }
}

impl ElfTarget for Stm32h743Bus {
    fn load_segment(&mut self, address: u32, end: u32, content: &[u8]) -> Result<(), ElfError> {
        let invalid = || ElfError::Segment(format!("H743 load span {address:#x}..{end:#x}"));
        let n = end.checked_sub(address).ok_or_else(invalid)?;
        let (i, index) = m::window(address, n).ok_or_else(invalid)?;
        let n = n as usize;
        if content.len() > n || i == 0 && content.len() != n {
            return Err(invalid());
        }
        if i == 0 {
            self.flash_if.repair(index, n);
        }
        let data = &mut self.memory[i][index..index + n];
        data[..content.len()].copy_from_slice(content);
        data[content.len()..].fill(0);
        Ok(())
    }
    fn load_flash(&mut self, offset: usize, b: &[u8]) {
        self.load_flash(offset, b)
    }

    fn load_sram(&mut self, offset: usize, b: &[u8]) {
        self.memory[2][offset..offset + b.len()].copy_from_slice(b)
    }
}
