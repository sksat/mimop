//! Fixed request wiring (RM0008 Table 78). Channel indices here are zero based.
use super::*;
use essiun_st_ip::dma_channel::{self, ChannelDmaPort, DmaPortError, DmaStart, bit::*, reg::*};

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

    pub(crate) fn dma_lines(&mut self) -> Option<[bool; 7]> {
        if !self.sample_dma {
            return None;
        }
        let clocked = self.controller_clocked(0);
        let lines = std::array::from_fn(|i| clocked && self.dma.irq(i));
        self.sample_dma = false;
        Some(lines)
    }

    pub(super) fn write_dma(&mut self, offset: u32, value: u32, lanes: u32) {
        self.sample_dma = true;
        if let Some(ch) = self.dma.write(offset, value, lanes) {
            let ccr = self.dma.read(bank(ch));
            let par = self.dma.read(bank(ch) + 8);
            let reason = match dma_channel::validate_start(self, 0, ch) {
                DmaStart::Unsupported(reason) => Some(reason),
                DmaStart::Valid if ccr & MEM2MEM == 0 => {
                    // Only a matching DR access acknowledges the level. An unrelated
                    // CPAR would keep a circular transfer running indefinitely.
                    match usart_route(ch) {
                        Some((id, signal))
                            if par == id.base() + usart::reg::DR
                                && (ccr & DIR != 0) == (signal == Signal::Tx)
                                && ccr & PINC == 0 =>
                        {
                            None
                        }
                        _ if ccr & PINC == 0 && Instance::valid_dma(ch, par, ccr & DIR != 0) => {
                            None
                        }
                        None if par == ADC1_DR && ccr & (DIR | PINC) == 0 => None,
                        _ => Some("DMA1 unsupported request address, direction or PINC"),
                    }
                }
                _ => None,
            };
            if let Some(reason) = reason {
                self.unsupported = Some(format!("unsupported: {reason}"));
                return;
            }
        }
        self.service_dma(false);
    }

    // Peripheral requests are sampled at their source. MEM2MEM and a TXE
    // reasserted by an empty shift register get a follow-up HCLK deadline.
    pub(super) fn service_dma(&mut self, due: bool) {
        let previous = self.dma_due.take();
        if self.controller_clocked(0) && self.unsupported.is_none() {
            if due || (0..7).any(|ch| self.dma_ready(ch, false)) {
                dma_channel::service(self, 0);
            }
            if (0..7).any(|ch| self.dma_ready(ch, true)) {
                self.dma_due = self.now.0.checked_add(1).map(Tick);
            }
        }
        if previous != self.dma_due {
            self.events_dirty.set(true);
        }
    }

    fn dma_ready(&self, ch: usize, include_memory: bool) -> bool {
        let ccr = self.dma.read(bank(ch));
        ccr & EN != 0
            && self.dma.read(bank(ch) + 4) != 0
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
    fn read(&mut self, address: u32, n: usize) -> Result<u32, DmaPortError> {
        match Self::decode(address) {
            Some(Target::Serial(id, o)) if o == id.dr() => {
                self.read(address, width(n)).map_err(|_| DmaPortError)
            }
            Some(
                Target::Flash(_)
                | Target::Sram(_)
                | Target::Adc(0, adc::reg::DR)
                | Target::Usart(_, usart::reg::DR),
            ) => self.read(address, width(n)).map_err(|_| DmaPortError),
            _ => Err(DmaPortError),
        }
    }
    fn write(&mut self, address: u32, n: usize, value: u32) -> Result<(), DmaPortError> {
        match Self::decode(address) {
            Some(Target::Sram(_)) => self
                .write(address, width(n), value)
                .map_err(|_| DmaPortError),
            Some(Target::Serial(id, o)) if o == id.dr() && self.clocked(id.gate()) => {
                let (_, lanes) = access_lanes(address, width(n));
                self.write_serial(id, o, value, lanes);
                Ok(())
            }
            Some(Target::Usart(i, usart::reg::DR))
                if self.clocked(UsartId::ALL[i].peripheral_id()) =>
            {
                let (_, lanes) = access_lanes(address, width(n));
                self.events_dirty.set(true);
                self.sample_serial = true;
                self.usart[i].write(usart::reg::DR, value, lanes, self.now);
                Ok(())
            }
            _ => Err(DmaPortError),
        }
    }
    fn dma_irq_dirty(&mut self) {
        self.sample_dma = true;
    }
    fn transfer_complete(&mut self, _: usize, _: usize) {}
}
