use super::*;
use crate::{
    exti::reg::*,
    pwr::{bit::*, reg::CR1},
    rcc::bit::{PWREN, SYSCFGEN},
    usart::reg::{ISR, RDR},
};
const ASCR: u32 = 0x2c;
const MEM_REMAP: u32 = 0x10f;

use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, width_bytes};
use essiun_st_ip::merge;
use essiun_stm32_mainline::bus::{MainlineBus, PollBus};

#[derive(Clone, Copy)]
enum Target {
    Flash(usize),
    Sram(usize),
    Rcc,
    Pwr,
    Acr,
    Dbg(usize),
    Gpio(PortId),
    Syscfg,
    Exti,
    Usart(UsartId),
    Tim(TimId),
    Dma(usize),
}
impl Stm32l476Bus {
    fn decode(a: u32) -> Option<Target> {
        if a < m::FLASH_SIZE {
            return Some(Target::Flash(a as usize));
        }
        let offset = a.wrapping_sub(m::FLASH_BASE);
        if offset < m::FLASH_SIZE {
            return Some(Target::Flash(offset as usize));
        }
        if let Some(off) = Self::sram_offset(a, 1) {
            return Some(Target::Sram(off));
        }
        let off = a & 0x3fc;
        Some(match a & !1023 {
            m::DMA1_BASE => Target::Dma(0),
            m::DMA2_BASE => Target::Dma(1),
            base @ m::TIM2_BASE..=m::TIM7_BASE => {
                Target::Tim(TimId::ALL[((base - m::TIM2_BASE) / 1024) as usize])
            }
            m::RCC_BASE => Target::Rcc,
            m::PWR_BASE => Target::Pwr,
            m::DBGMCU_BASE if off <= 16 => Target::Dbg((off / 4) as usize),
            m::FLASH_INTERFACE_BASE if off == 0 => Target::Acr,
            m::GPIOA_BASE..=m::GPIOH_BASE => {
                Target::Gpio(PortId::ALL[((a - m::GPIOA_BASE) / 1024) as usize])
            }
            m::SYSCFG_BASE if off <= 0x24 => Target::Syscfg,
            m::EXTI_BASE => Target::Exti,
            base => Target::Usart(UsartId::ALL.into_iter().find(|id| id.base() == base)?),
        })
    }
    fn check(&self, address: u32, width: AccessWidth) -> Result<Target, BusError> {
        if !address.is_multiple_of(width_bytes(width)) {
            return Err(BusError::Alignment { address, width });
        }
        Self::decode(address).ok_or(BusError::Unmapped { address })
    }
    fn enabled(&self, t: Target) -> bool {
        match t {
            Target::Tim(id) => self.rcc.gate(APB1ENR1, id as u8),
            Target::Dma(d) => self.rcc.gate(AHB1ENR, d as u8),
            Target::Gpio(p) => self.rcc.gate(AHB2ENR, p as u8),
            Target::Syscfg => self.rcc.gate(APB2ENR, SYSCFGEN),
            Target::Pwr => self.rcc.gate(APB1ENR1, PWREN),
            Target::Usart(id) => {
                let (en, b) = id.gate();
                self.rcc.gate(en, b)
            }
            _ => true,
        }
    }
    pub fn peek(&self, a: u32, width: usize) -> Option<u32> {
        if !(1..=4).contains(&width) {
            return None;
        }
        let bytes = match Self::decode(a)? {
            Target::Flash(i) => self.flash.get(i..i + width)?,
            Target::Sram(i) => self.sram.get(i..i + width)?,
            _ => return None,
        };
        let mut word = [0; 4];
        word[..width].copy_from_slice(bytes);
        Some(u32::from_le_bytes(word))
    }
    pub(super) fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let target = self.check(address, width)?;
        if !self.enabled(target) {
            return Ok(0);
        }
        let off = address & 0x3fc;
        let (shift, lanes) = lane(address, width);
        let word = match target {
            Target::Flash(_) | Target::Sram(_) => {
                return self
                    .peek(address, width_bytes(width) as usize)
                    .ok_or(BusError::Unmapped { address });
            }
            Target::Tim(id) => self.tim[id.index()].read(off, self.now),
            Target::Dma(d) => self.read_dma(d, off),
            Target::Rcc => self.rcc.read(off),
            Target::Acr => self.acr,
            Target::Dbg(0) => 0x1000_6415,
            Target::Dbg(i) => self.dbg[i - 1],
            Target::Pwr => self.pwr.read(off),
            Target::Exti => self.exti.read(off),
            Target::Syscfg => self.syscfg.read(off),
            Target::Gpio(id) if off == ASCR => self.ascr[id.index()] as u32,
            Target::Gpio(id) => self.gpio[id.index()].read_lanes(off, lanes),
            Target::Usart(id) => {
                let now = self.now;
                self.usart_mut(id).read(off, now)
            }
        };
        Ok((word & lanes) >> shift)
    }
    pub(super) fn write(
        &mut self,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), BusError> {
        let target = self.check(address, width)?;
        if !self.enabled(target) {
            return Ok(());
        }
        let off = address & 0x3fc;
        let (shift, lanes) = lane(address, width);
        let v = value << shift;
        match target {
            Target::Flash(_) => return Err(BusError::ReadOnly { address }),
            Target::Sram(i) => {
                let len = width_bytes(width) as usize;
                self.sram[i..i + len].copy_from_slice(&value.to_le_bytes()[..len]);
                return Ok(());
            }
            Target::Tim(id) => self.write_timer(id, off, v, lanes),
            Target::Dma(d) => self.write_dma(d, off, v, lanes),
            Target::Rcc => self.write_rcc(off, v, lanes),
            Target::Dbg(0) => {}
            Target::Dbg(i) => self.dbg[i - 1] = merge(self.dbg[i - 1], v, lanes, DBG_MASKS[i - 1]),
            Target::Acr => {
                let old = self.acr;
                self.acr = merge(old, v, lanes, 0x6707);
                if (self.acr ^ old) & LATENCY != 0 {
                    self.check_limits();
                }
            }
            Target::Pwr => {
                let old = self.pwr.read(CR1);
                self.pwr.write(off, v, lanes, self.now);
                if (self.pwr.read(CR1) ^ old) & (LPR | VOS) != 0 {
                    self.check_limits();
                }
            }
            Target::Exti => self.exti.write(off, v, lanes),
            Target::Syscfg => {
                self.syscfg.write(off, v, lanes);
                if off == MEMRMP && self.syscfg.read(MEMRMP) & MEM_REMAP != 0 {
                    self.unsupported = Some("unsupported STM32L476 MEMRMP remap".into());
                }
                if (EXTICR1..=EXTICR4).contains(&off) {
                    self.sample_exti(true);
                }
            }
            Target::Gpio(id) if off == ASCR => {
                let a = &mut self.ascr[id.index()];
                *a = merge(*a as u32, v, lanes, 65535) as u16;
            }
            Target::Gpio(id) => {
                self.gpio_mut(id).write(off, v, lanes);
            }
            Target::Usart(id) => {
                let u = &mut self.usart[id.index()];
                u.write(off, v, lanes, self.now);
                if let Some(reason) = u.unsupported() {
                    self.unsupported =
                        Some(format!("unsupported STM32L476 {} {reason}", id.name()));
                }
            }
        }
        self.deadline.set(None);
        Ok(())
    }
}
fn lane(a: u32, width: AccessWidth) -> (u32, u32) {
    let shift = (a & 3) * 8;
    (shift, (!0u32 >> (32 - width_bytes(width) * 8)) << shift)
}
impl MainlineBus for Stm32l476Bus {
    const FLASH_BASE: u32 = m::FLASH_BASE;
    const FLASH_SIZE: u32 = m::FLASH_SIZE;
    const SRAM_BASE: u32 = m::SRAM_BASE;
    const SRAM_SIZE: u32 = m::SRAM_SIZE;
    const FLASH_STORE_MMIO: bool = false;
    fn sram_offset(a: u32, len: u32) -> Option<usize> {
        let i = a.wrapping_sub(m::SRAM2_BASE);
        let off = if i < m::SRAM2_SIZE {
            m::SRAM1_SIZE + i
        } else {
            a.wrapping_sub(m::SRAM_BASE)
        };
        (off < m::SRAM_SIZE && len <= m::SRAM_SIZE - off).then_some(off as usize)
    }
    fn set_now(&mut self, now: Tick) {
        self.set_now(now);
    }
    type ReadMark = ();
    fn read_mark(&self) {}
    fn read_needs_boundary(&self, _: (), a: u32) -> bool {
        let target = crate::cpu_bus::CpuBus::alias(a).map_or(a, |(t, _)| t);
        use crate::tim::reg::{CCR1, CCR4};
        UsartId::ALL.iter().any(|id| target & !3 == id.base() + RDR)
            || ((CCR1..=CCR4).contains(&(target & 0x3fc))
                && matches!(Self::decode(target), Some(Target::Tim(_))))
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
        matches!(
            self.check(address, width),
            Ok(Target::Rcc | Target::Pwr | Target::Exti)
        ) || (address & 0x3fc == ISR && matches!(Self::decode(address), Some(Target::Usart(_))))
    }
    fn poll_value(&self, address: u32, width: AccessWidth, now: Tick) -> Option<(u32, Tick)> {
        let deadline = self.next_event().unwrap_or(Tick(u64::MAX));
        if deadline <= now {
            return None;
        }
        let off = address & 0x3fc;
        let target = self.check(address, width).ok()?;
        let value = match target {
            _ if !self.enabled(target) => 0,
            Target::Rcc => self.rcc.read(off),
            Target::Pwr => self.pwr.read(off),
            Target::Exti => self.exti.read(off),
            Target::Usart(id) if off == ISR => self.usart(id).peek(off)?,
            _ => return None,
        };
        let (shift, lanes) = lane(address, width);
        Some(((value & lanes) >> shift, deadline))
    }
}
impl BusAccessor<()> for Stm32l476Bus {
    fn read8(&mut self, _: &(), address: u32) -> Result<u8, BusError> {
        self.read(address, AccessWidth::Byte)
            .map(|value| value as u8)
    }

    fn read16(&mut self, _: &(), address: u32) -> Result<u16, BusError> {
        self.read(address, AccessWidth::HalfWord)
            .map(|value| value as u16)
    }

    fn read32(&mut self, _: &(), address: u32) -> Result<u32, BusError> {
        self.read(address, AccessWidth::Word)
    }

    fn write8(&mut self, _: &(), address: u32, value: u8) -> Result<(), BusError> {
        self.write(address, AccessWidth::Byte, value as u32)
    }

    fn write16(&mut self, _: &(), address: u32, value: u16) -> Result<(), BusError> {
        self.write(address, AccessWidth::HalfWord, value as u32)
    }

    fn write32(&mut self, _: &(), address: u32, value: u32) -> Result<(), BusError> {
        self.write(address, AccessWidth::Word, value)
    }

    // Mainline cache tags include the live halfwords. Both aliases therefore
    // invalidate stale decodes implicitly, including after bit-band writes.
    fn fetch16_fast(&self, _: &(), address: u32) -> Option<u16> {
        if address & 1 != 0 {
            return None;
        }
        self.peek(address, 2).map(|x| x as u16)
    }

    fn probe(
        &self,
        _: &(),
        address: u32,
        width: AccessWidth,
        _: BusAccessKind,
    ) -> Result<(), BusError> {
        self.check(address, width).map(|_| ())
    }
}
