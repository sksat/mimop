use super::*;
use crate::{
    gpio::reg::{IDR, ODR},
    pwr::reg::SR2,
    tim::reg::{CNT, SR},
};
use mimop_cortex_m::v7m::bus::PollBus;
use mimop_stm32_common::ip::dma_channel::reg as dma;

impl Stm32l476Bus {
    // RM0351. Exclude destructive reads (RDR, input capture, GPIO lock)
    // even when a disabled peripheral would currently read as zero.
    fn poll_target(&self, address: u32, width: AccessWidth) -> Option<Target> {
        let t = self.check(address, width).ok()?;
        let off = address & 0x3fc;
        let allowed = match t {
            Target::Adc => matches!(off, 0 | 8 | 0x100 | 0x108 | 0x200 | 0x208 | 0x300),
            // SPI SR participates in the OVR and MODF clear sequences.
            Target::I2c(_) => off == crate::i2c::reg::ISR,
            Target::Usart(_) => off == ISR,
            Target::Tim(_) => matches!(off, SR | CNT),
            Target::Rcc => matches!(off, CR | CFGR | CSR | BDCR),
            Target::Pwr => off == SR2,
            Target::Acr => true,
            Target::Gpio(_) => matches!(off, IDR | ODR),
            Target::Dma(_) if width == AccessWidth::Word => {
                const CNDTR1: u32 = dma::CHANNEL_BASE + 4;
                off == dma::ISR
                    || (CNDTR1..CNDTR1 + 7 * dma::CHANNEL_STRIDE).contains(&off)
                        && (off - CNDTR1).is_multiple_of(dma::CHANNEL_STRIDE)
            }
            _ => false,
        };
        allowed.then_some(t)
    }
}
impl PollBus for Stm32l476Bus {
    type Chip = crate::chip::Stm32l476;
    fn peek(&self, address: u32, width: usize) -> Option<u32> {
        self.peek(address, width)
    }
    fn next_event(&self) -> Option<Tick> {
        self.next_event()
    }
    fn is_poll_register(&self, address: u32, width: AccessWidth) -> bool {
        self.poll_target(address, width).is_some()
    }

    fn poll_value(&self, address: u32, width: AccessWidth, now: Tick) -> Option<(u32, Tick)> {
        let target = self.poll_target(address, width)?;
        let off = address & 0x3fc;
        let mut deadline = self.next_event().unwrap_or(Tick(u64::MAX));
        if deadline <= now {
            return None;
        }
        let value = match target {
            _ if !self.enabled(target) => 0,
            Target::Tim(id) => {
                // A flag or count can change before the next IRQ/DMA deadline.
                let mut timer = self.tim(id).clone();
                let value = timer.read(off, now);
                let due = if off == SR {
                    timer.flag_deadline()
                } else {
                    timer.counter_deadline()
                }
                .ok()?;
                if let Some(due) = due {
                    deadline = deadline.min(due);
                }
                value
            }
            Target::Adc => self.adc.peek(off),
            Target::Rcc => self.rcc.read(off),
            Target::Pwr => self.read_power(off),
            Target::Acr => self.acr,
            Target::I2c(id) => self.links.i2c[id.index()].clone().read(off, now),
            Target::Usart(id) => self.usart(id).peek(off)?,
            Target::Gpio(id) if off == IDR => u32::from(self.gpio(id).pad_levels()),
            Target::Gpio(id) => self.gpio(id).config(off),
            Target::Dma(d) => self.read_dma(d, off),
            _ => unreachable!(),
        };
        let (shift, lanes) = lane(address, width);
        (now < deadline).then_some(((value & lanes) >> shift, deadline))
    }
}
