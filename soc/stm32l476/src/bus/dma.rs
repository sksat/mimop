use super::*;
use crate::{
    dma_map::{self, Request::*},
    usart::reg::{RDR, TDR},
};
use mimop::bus::AccessWidth;
use mimop_stm32_common::ip::{
    dma_channel::{self, ChannelDmaPort, DmaPortError, DmaStart, bit::*, reg::*},
    dma_cselr::OFFSET,
};

const CPAR: u32 = 8;
fn width(n: usize) -> AccessWidth {
    match n {
        1 => AccessWidth::Byte,
        2 => AccessWidth::HalfWord,
        _ => AccessWidth::Word,
    }
}
impl Stm32l476Bus {
    fn selection(&self, d: usize, ch: usize) -> Option<dma_map::Request> {
        dma_map::request(d, ch, self.cselr[d].selected(ch))
    }
    pub(super) fn read_dma(&self, d: usize, off: u32) -> u32 {
        if off == OFFSET {
            self.cselr[d].read()
        } else {
            self.dma[d].read(off)
        }
    }
    pub(super) fn write_dma(&mut self, d: usize, off: u32, v: u32, lanes: u32) {
        self.dirty.dma |= 1 << d;
        if off >= CHANNEL_BASE
            && (off - CHANNEL_BASE).is_multiple_of(CHANNEL_STRIDE)
            && lanes & EN != 0
            && v & EN == 0
            && self.dma[d].read(off) & (MEM2MEM | EN) == EN
        {
            self.transfer_complete(d, ((off - CHANNEL_BASE) / CHANNEL_STRIDE) as usize);
        }
        if off == OFFSET {
            self.cselr[d].write(v, lanes);
            for ch in 0..7 {
                self.validate_channel(d, ch);
            }
        } else if let Some(ch) = self.dma[d].write(off, v, lanes) {
            self.validate_channel(d, ch);
        }
    }
    fn validate_channel(&mut self, d: usize, ch: usize) {
        let bank = CHANNEL_BASE + ch as u32 * CHANNEL_STRIDE;
        let ccr = self.dma[d].read(bank);
        if ccr & EN == 0 {
            return;
        }
        if let DmaStart::Unsupported(reason) = dma_channel::validate_start(self, d, ch) {
            self.attention
                .set_unsupported(format!("unsupported STM32L476 {reason}"));
            return;
        }
        if ccr & MEM2MEM != 0 {
            return;
        }
        // A mismatched peripheral access cannot acknowledge a level request.
        // Timer pulses are independent of CPAR and can drive e.g. GPIO writes.
        let (addr, dir) = match self.selection(d, ch) {
            Some(Dfsdm(i)) => {
                let addr = m::DFSDM1_BASE + 0x118 + i as u32 * 128;
                (
                    addr + (self.dma[d].read(bank + CPAR).wrapping_sub(addr) & 4),
                    0,
                )
            }
            Some(Adc1) => (m::ADC1_BASE + if self.adc.packed() { 0x30c } else { 64 }, 0),
            Some(Adc2) => (m::ADC2_BASE + 64, 0),
            Some(Adc3) => (m::ADC3_BASE + 64, 0),
            Some(Sai(i, j)) => (
                m::SAI1_BASE + 1024 * i as u32 + 32 * (1 + j as u32),
                ccr & DIR,
            ),
            Some(SpiTx(id)) => (id.base() + crate::spi::reg::DR, DIR),
            Some(SpiRx(id)) => (id.base() + crate::spi::reg::DR, 0),
            Some(I2cTx(id)) => (id.base() + crate::i2c::reg::TXDR, DIR),
            Some(I2cRx(id)) => (id.base() + crate::i2c::reg::RXDR, 0),
            Some(Tx(id)) => (id.base() + TDR, DIR),
            Some(Rx(id)) => (id.base() + RDR, 0),
            _ => return,
        };
        if self.dma[d].read(bank + CPAR) != addr || ccr & (DIR | PINC) != dir {
            self.attention.set_unsupported(format!(
                "unsupported STM32L476 DMA{} request address, direction or PINC",
                d + 1
            ));
        }
    }
    pub(super) fn dma_deadline(&self) -> Option<Tick> {
        let ready = self.timer_requests.pending()
            || (0..2).any(|d| self.controller_clocked(d) && (0..7).any(|ch| self.ready(d, ch)));
        if ready {
            self.now.0.checked_add(1).map(Tick)
        } else {
            None
        }
    }
    pub(super) fn service_dma(&mut self) {
        for d in 0..2 {
            dma_channel::service(self, d);
        }
        self.timer_requests.clear();
    }
    pub(super) fn sample_dma(&self, nvic: &mut Nvic, dirty: u8) {
        for (d, irqs) in dma_map::IRQ.into_iter().enumerate() {
            if dirty & (1 << d) == 0 {
                continue;
            }
            for (ch, irq) in irqs.into_iter().enumerate() {
                nvic.set_line(irq, self.rcc.gate(AHB1ENR, d as u8) && self.dma[d].irq(ch));
            }
        }
    }
}
impl ChannelDmaPort<7> for Stm32l476Bus {
    fn source_busy(&self, a: u32) -> bool {
        self.programmer.waits(a, self.flash.len())
    }

    fn timer_burst(&self, address: u32) -> Option<(u32, u32)> {
        crate::tim::TimId::ALL
            .into_iter()
            .zip(&self.tim)
            .find(|(id, _)| id.base() + 0x4c == address)
            .map(|(id, t)| t.dma_window(id.base()))
    }
    fn dma(&self, d: usize) -> &ChannelDma<7> {
        &self.dma[d]
    }
    fn dma_mut(&mut self, d: usize) -> &mut ChannelDma<7> {
        &mut self.dma[d]
    }
    fn controller_clocked(&self, d: usize) -> bool {
        !self.power.stopped() && self.rcc.gate(AHB1ENR, d as u8)
    }
    fn request(&self, d: usize, ch: usize) -> bool {
        match self.selection(d, ch) {
            Some(Dfsdm(i)) => {
                let par = self.dma[d].read(CHANNEL_BASE + ch as u32 * CHANNEL_STRIDE + CPAR);
                self.rcc.gate(0x60, 24) && self.dfsdm.dma(i, par & 4 != 0)
            }
            Some(Sai(i, j)) => self.links.sai.as_ref().is_some_and(|a| {
                a.dma(
                    i,
                    j,
                    self.dma[d].read(CHANNEL_BASE + ch as u32 * CHANNEL_STRIDE) & DIR != 0,
                )
            }),
            Some(SpiTx(id)) => {
                self.links.spi[id.index()].tx_dma_request() && self.clocked(id.gate())
            }
            Some(SpiRx(id)) => {
                self.links.spi[id.index()].rx_dma_request() && self.clocked(id.gate())
            }
            Some(I2cTx(id)) => {
                self.links.i2c[id.index()].tx_dma_request() && self.clocked(id.gate())
            }
            Some(I2cRx(id)) => {
                self.links.i2c[id.index()].rx_dma_request() && self.clocked(id.gate())
            }
            Some(Tx(id)) => self.usart(id).tx_enabled() && self.usart(id).tx_dma_request(),
            Some(Rx(id)) => self.usart(id).rx_enabled() && self.usart(id).rx_dma_request(),
            Some(Timer(id, mask)) => {
                self.timer_requests.is_requested(id.index(), mask)
                    || matches!(id, crate::tim::TimId::Six | crate::tim::TimId::Seven)
                        && self.rcc.gate(0x58, 29)
                        && self
                            .dac
                            .dma
                            .request(usize::from(id == crate::tim::TimId::Seven))
            }
            req => {
                self.adc_enabled()
                    && req
                        .and_then(dma_map::Request::adc_index)
                        .is_some_and(|i| self.adc.request(i))
            }
        }
    }
    fn read(&mut self, address: u32, n: usize) -> Result<u32, DmaPortError> {
        self.read(address, width(n)).map_err(|_| DmaPortError)
    }
    fn write(&mut self, address: u32, n: usize, v: u32) -> Result<(), DmaPortError> {
        self.write(address, width(n), v).map_err(|_| DmaPortError)
    }
    fn dma_irq_dirty(&mut self) {
        self.dirty.dma = 3;
    }
    fn transfer_complete(&mut self, d: usize, ch: usize) {
        use dma_map::Request::{SpiRx, SpiTx};
        if self.dma[d].read(CHANNEL_BASE + ch as u32 * CHANNEL_STRIDE) & MEM2MEM != 0 {
            return;
        }
        match self.selection(d, ch) {
            Some(SpiRx(id)) => self.links.spi[id.index()].dma_complete(false),
            Some(SpiTx(id)) => self.links.spi[id.index()].dma_complete(true),
            _ => {}
        }
        if let Some(i) = self.selection(d, ch).and_then(dma_map::Request::adc_index) {
            self.adc.dma_done(i);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{
        Deserialize,
        de::value::{Error, U32Deserializer},
    };
    #[test]
    fn corrupt_selection_rejected_on_either_controller() {
        for d in 0..2 {
            let mut b = Stm32l476Bus::new(false);
            b.cselr[d] = DmaCselr::deserialize(U32Deserializer::<Error>::new(1 << 28)).unwrap();
            assert!(b.validate_restored().is_err());
        }
    }
}
