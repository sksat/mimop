//! Fixed request wiring (RM0008 Table 78). Channel indices here are zero based.
use super::*;
use mimop_stm32_common::ip::dma_channel::{
    self, ChannelDmaPort, DmaPortError, DmaStart, bit::*, reg::*,
};

fn is_dmar(address: u32) -> bool {
    matches!(Stm32f103Bus::decode(address), Some(Target::Tim(_, offset)) if offset & !3 == tim_reg::DMAR)
}

fn bank(ch: usize) -> u32 {
    CHANNEL_BASE + ch as u32 * CHANNEL_STRIDE
}

const ADC1_DR: u32 = m::ADC1_BASE + adc::reg::DR;

fn usart_route(ch: usize) -> Option<(UsartId, Signal)> {
    use UsartId::*;
    match ch {
        1 => Some((Three, Signal::Tx)),
        2 => Some((Three, Signal::Rx)),
        3 => Some((One, Signal::Tx)),
        4 => Some((One, Signal::Rx)),
        5 => Some((Two, Signal::Rx)),
        6 => Some((Two, Signal::Tx)),
        _ => None,
    }
}

impl Stm32f103Bus {
    pub(super) fn i2c_dma_count(&self, id: crate::i2c::I2cId) -> u32 {
        let c = bank(id.dma_channels().0 - 1);
        if self.controller_clocked(0)
            && self.dma.read(c) & (MEM2MEM | DIR | EN) == EN
            && self.dma.read(c + 8) == id.base() + crate::i2c::reg::DR
        {
            self.dma.read(c + 4)
        } else {
            0
        }
    }
    pub fn dma1(&self) -> &ChannelDma<7> {
        &self.dma
    }

    pub(super) fn write_dma(&mut self, offset: u32, value: u32, lanes: u32) {
        self.dirty_lines |= if (CHANNEL_BASE..bank(7)).contains(&offset) {
            1 << (8 + (offset - CHANNEL_BASE) / CHANNEL_STRIDE)
        } else {
            DMA
        };
        if let Some(ch) = self.dma.write(offset, value, lanes) {
            let ccr = self.dma.read(bank(ch));
            let par = self.dma.read(bank(ch) + 8);
            let reason = match dma_channel::validate_start(self, 0, ch) {
                DmaStart::Unsupported(reason) => Some(reason),
                DmaStart::Valid if ccr & MEM2MEM == 0 && is_dmar(par) => {
                    Some("TIM DMA burst (DMAR)")
                }
                _ => None,
            };
            if let Some(reason) = reason {
                self.attention
                    .set_unsupported(format!("unsupported: {reason}"));
                return;
            }
        }
        self.service_dma(false);
    }

    fn timer_request(&self, ch: usize) -> bool {
        use TimId::*;
        use mimop_stm32_common::ip::tim::dma_request::{CC1, CC2, CC3, CC4, COM, TRIG, UP};
        let pulse = |id: TimId, mask| self.timer_requests.is_requested(id.index(), mask);
        match ch + 1 {
            1 => pulse(Two, CC3) || pulse(Four, CC1),
            2 => pulse(One, CC1) || pulse(Two, UP) || pulse(Three, CC3),
            3 => pulse(One, CC2) || pulse(Three, CC4 | UP),
            4 => pulse(One, CC4 | COM | TRIG) || pulse(Four, CC2),
            5 => pulse(One, UP) || pulse(Two, CC1) || pulse(Four, CC3),
            6 => pulse(One, CC3) || pulse(Three, CC1 | TRIG),
            7 => pulse(Two, CC2 | CC4) || pulse(Four, UP),
            _ => false,
        }
    }
    fn level_request(&self, ch: usize) -> bool {
        if ch == 0 {
            return self.adc[0].dma_request();
        }
        self.device_request(ch)
            || usart_route(ch).is_some_and(|(id, signal)| {
                let u = self.usart(id);
                match signal {
                    Signal::Tx => u.tx_enabled() && u.tx_dma_request(),
                    Signal::Rx => u.rx_enabled() && u.rx_dma_request(),
                }
            })
    }

    // Peripheral requests are sampled at their source. MEM2MEM and a TXE
    // reasserted by an empty shift register get a follow-up HCLK deadline.
    pub(super) fn service_dma(&mut self, due: bool) {
        if self.dma_servicing {
            return;
        }
        let previous = self.dma_due.take();
        if self.timer_requests.pending() {
            self.events_dirty.set(true);
        }

        if self.controller_clocked(0)
            && !self.attention.has_unsupported()
            && (due || (0..7).any(|ch| self.dma_ready(ch, false)))
        {
            self.dma_servicing = true;
            dma_channel::service(self, 0);
            self.dma_servicing = false;
        }
        self.timer_requests.clear();
        if self.controller_clocked(0)
            && !self.attention.has_unsupported()
            && (0..7).any(|ch| self.dma_ready(ch, true))
        {
            self.dma_due = self.now.0.checked_add(1).map(Tick);
        }
        if previous != self.dma_due {
            self.events_dirty.set(true);
        }
    }

    fn dma_ready(&self, ch: usize, include_memory: bool) -> bool {
        let ccr = self.dma.read(bank(ch));
        ccr & EN != 0
            && self.dma.read(bank(ch) + 4) != 0
            && !self.source_busy(self.dma.source(ch))
            && if ccr & MEM2MEM != 0 {
                include_memory
            } else {
                self.request(0, ch)
            }
    }
}

fn width(n: usize) -> AccessWidth {
    match n {
        1 => AccessWidth::Byte,
        2 => AccessWidth::HalfWord,
        _ => AccessWidth::Word,
    }
}
impl ChannelDmaPort<7> for Stm32f103Bus {
    fn source_busy(&self, a: u32) -> bool {
        self.flash_if.deadline().is_some() && (a & !0x08000000) < self.flash.len() as u32
    }

    fn dma(&self, _: usize) -> &ChannelDma<7> {
        &self.dma
    }
    fn dma_mut(&mut self, _: usize) -> &mut ChannelDma<7> {
        &mut self.dma
    }
    fn controller_clocked(&self, _: usize) -> bool {
        self.clocked(PeripheralId::Dma1)
    }
    fn request(&self, _: usize, ch: usize) -> bool {
        self.timer_request(ch) || self.level_request(ch)
    }
    fn check_item(
        &mut self,
        _: usize,
        ch: usize,
        ccr: u32,
        par: u32,
        mar: u32,
    ) -> Result<(), DmaPortError> {
        let tx = ccr & DIR != 0;
        let memory = |a, read| match Self::decode(a) {
            Some(Target::Flash) => read,
            Some(Target::Sram(_)) => true,
            _ => false,
        };
        if !memory(mar, tx) {
            return Err(DmaPortError);
        }
        if ccr & MEM2MEM != 0 {
            return memory(par, !tx).then_some(()).ok_or(DmaPortError);
        }
        if is_dmar(par) {
            self.attention
                .set_unsupported("unsupported: TIM DMA burst (DMAR)".into());
            return Err(DmaPortError);
        }
        // CPAR does not identify the requester. Enforce DR acknowledgement
        // only when a level asserts on this wired-OR channel.
        if self.level_request(ch) {
            let valid = usart_route(ch).is_some_and(|(id, signal)| {
                par == id.base() + usart::reg::DR && tx == (signal == Signal::Tx)
            }) || Instance::valid_dma(ch, par, tx)
                || (ch == 0 && par == ADC1_DR && !tx);
            if !valid || ccr & PINC != 0 {
                self.attention.set_unsupported(
                    "unsupported: DMA1 unsupported request address, direction or PINC".into(),
                );
                return Err(DmaPortError);
            }
        }
        Ok(())
    }
    fn read(&mut self, address: u32, n: usize) -> Result<u32, DmaPortError> {
        self.read(address, width(n)).map_err(|_| DmaPortError)
    }
    fn write(&mut self, address: u32, n: usize, value: u32) -> Result<(), DmaPortError> {
        self.write(address, width(n), value)
            .map_err(|_| DmaPortError)
    }
    fn dma_irq_dirty(&mut self) {
        self.dirty_lines |= DMA;
    }
    fn transfer_complete(&mut self, _: usize, ch: usize) {
        use mimop_stm32_common::ip::dma_channel::{
            bit::{DIR, MEM2MEM},
            reg::{CHANNEL_BASE, CHANNEL_STRIDE},
        };
        let base = CHANNEL_BASE + CHANNEL_STRIDE * ch as u32;
        let config = self.dma.read(base);
        if config & MEM2MEM == 0 {
            self.serial_dma_complete(self.dma.read(base + 8), config & DIR != 0);
        }
    }
}
