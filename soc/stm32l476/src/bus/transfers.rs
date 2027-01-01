mod poll;
use super::*;
use crate::{
    exti::reg::*,
    pwr::{bit::*, reg::CR1},
    rcc::bit::{PWREN, SYSCFGEN},
    usart::reg::{ISR, RDR},
};
const ASCR: u32 = 0x2c;
// RM0351 Debug support: REV_ID 0x1000/0x1001/0x1003/0x1007 denote revisions 1–4.
const DBGMCU_IDCODE: u32 = 0x1007_6415;

use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError, width_bytes};
use mimop_cortex_m::v7m::bus::V7mBus;
use mimop_stm32_common::ip::merge;

#[derive(Clone, Copy)]
enum Target {
    Opamp,
    Comp,
    Dfsdm,
    Dac,
    Adc,
    Rcc,
    Pwr,
    Acr,
    FlashIf,
    Rtc,
    Fmc,
    Crc,
    Iwdg,
    Lptim(usize),
    Wwdg,
    Can(u32),
    Usb(u32),
    Dbg(usize),
    Gpio(PortId),
    Syscfg,
    Exti,
    Spi(SpiId),
    I2c(I2cId),
    Usart(UsartId),
    Tim(TimId),
    Dma(usize),
}
use mimop_stm32_common::bus::Register;
impl Target {
    fn register(&self, address: u32) -> Register {
        use Register::*;
        use Target::*;
        let off = address & 0x3fc;
        match self {
            // RM0351 §§5.4, 11.6, 14.5, 30–38, 39.9, 40.8, 42.6.
            Dma(_) | Can(_) => WordOnly,
            // RM0351 §3.7.3 requires one word per key.
            FlashIf if off == 8 => WordOnly,
            Gpio(_) => Register::gpio(address),
            Crc => Register::crc(address),
            Spi(_) if off == 12 => Native,
            Spi(_) | Iwdg | Wwdg | Tim(_) | Pwr => ApbHalf,
            I2c(_) | Usart(_) if matches!(off, 36 | 40) => Native,
            Opamp | Comp | Dfsdm | Dac | I2c(_) | Usart(_) | Rtc | Syscfg | Exti | Lptim(_) => Apb,
            _ => Native,
        }
    }
}

impl Stm32l476Bus {
    fn flash_offset(a: u32) -> Option<usize> {
        let offset = a & !m::FLASH_BASE;
        (offset < m::FLASH_SIZE).then_some(offset as usize)
    }

    fn decode(a: u32) -> Option<Target> {
        if a.wrapping_sub(0x40006400) < 1024 {
            return Some(Target::Can(a - 0x40006400));
        }
        if a.wrapping_sub(m::OTG_FS_GLOBAL_BASE) < 65536 {
            return Some(Target::Usb(a - m::OTG_FS_GLOBAL_BASE));
        }
        let off = a & 0x3fc;
        Some(match a & !1023 {
            m::WWDG_BASE if off <= 8 => Target::Wwdg,
            m::RTC_BASE => Target::Rtc,
            m::FMC_BASE if mimop_stm32_common::ip::fmc::Fmc::implemented(off, false) => Target::Fmc,
            m::CRC_BASE => Target::Crc,
            m::LPTIM1_BASE | m::LPTIM2_BASE if off < 36 => {
                Target::Lptim(usize::from(a >= m::LPTIM2_BASE))
            }
            m::IWDG_BASE if off <= 16 => Target::Iwdg,
            m::DFSDM1_BASE if off < 0x300 => Target::Dfsdm,
            m::OPAMP_BASE if off <= 0x18 => Target::Opamp,
            m::DAC_BASE if a & 0x3fc <= 0x4c => Target::Dac,
            m::ADC1_BASE => Target::Adc,
            m::DMA1_BASE => Target::Dma(0),
            m::DMA2_BASE => Target::Dma(1),
            m::RCC_BASE => Target::Rcc,
            m::PWR_BASE => Target::Pwr,
            m::DBGMCU_BASE if off <= 16 => Target::Dbg((off / 4) as usize),
            m::FLASH_INTERFACE_BASE if matches!(off, 8 | 12 | 16 | 20 | 24 | 32..=48 | 68..=80) => {
                Target::FlashIf
            }
            m::FLASH_INTERFACE_BASE if off == 0 => Target::Acr,
            m::GPIOA_BASE..=m::GPIOH_BASE => {
                Target::Gpio(PortId::ALL[((a - m::GPIOA_BASE) / 1024) as usize])
            }
            m::SYSCFG_BASE if matches!(off, 0x200 | 0x204) => Target::Comp,
            m::SYSCFG_BASE if off <= 0x24 || matches!(off, 0x30 | 0x34) => Target::Syscfg,
            m::EXTI_BASE => Target::Exti,
            m::SPI1_BASE => Target::Spi(SpiId::Spi1),
            m::SPI2_BASE => Target::Spi(SpiId::Spi2),
            m::SPI3_BASE => Target::Spi(SpiId::Spi3),
            m::I2C1_BASE => Target::I2c(I2cId::I2c1),
            m::I2C2_BASE => Target::I2c(I2cId::I2c2),
            m::I2C3_BASE => Target::I2c(I2cId::I2c3),
            base => {
                return TimId::decode(a).map(Target::Tim).or_else(|| {
                    UsartId::ALL
                        .into_iter()
                        .find(|id| id.base() == base)
                        .map(Target::Usart)
                });
            }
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
            Target::Fmc => self.rcc.gate(AHB3ENR, 0),
            Target::Rtc => self.rcc.read(APB1ENR1) & 1024 != 0,
            Target::Usb(_) => self.usb_enabled(),
            Target::Spi(id) => self.clocked(id.gate()),
            Target::I2c(id) => self.clocked(id.gate()),
            Target::Dfsdm => self.rcc.gate(APB2ENR, 24),
            Target::Opamp => self.rcc.gate(APB1ENR1, 30),
            Target::Dac => self.rcc.gate(APB1ENR1, 29),
            Target::Adc => self.adc_enabled(),
            Target::Tim(id) => self.timer_enabled(id),
            Target::Dma(d) => self.rcc.gate(AHB1ENR, d as u8),
            Target::Gpio(p) => self.rcc.gate(AHB2ENR, p as u8),
            Target::Comp | Target::Syscfg => self.rcc.gate(APB2ENR, SYSCFGEN),
            Target::Pwr => self.rcc.gate(APB1ENR1, PWREN),
            Target::Usart(id) => {
                let (en, b) = id.gate();
                self.rcc.gate(en, b)
            }
            _ => true,
        }
    }
    /// Side-effect-free read of flash, SRAM or the engineering bytes.
    pub fn peek(&self, a: u32, width: usize) -> Option<u32> {
        self.peek_memory(a, width).or_else(|| engineering(a, width))
    }
    // Every fetch and load takes this path; the engineering window stays out of it.
    fn peek_memory(&self, a: u32, width: usize) -> Option<u32> {
        let bytes = if let Some(i) = Self::flash_offset(a) {
            &self.flash[i..]
        } else {
            &self.sram[Self::sram_offset(a, 1)?..]
        };
        Some(match width {
            1 => bytes[0] as u32,
            2 => u16::from_le_bytes(*bytes.first_chunk()?) as u32,
            3 => u32::from_le_bytes([bytes[0], *bytes.get(1)?, *bytes.get(2)?, 0]),
            4 => u32::from_le_bytes(*bytes.first_chunk()?),
            _ => return None,
        })
    }
    pub(super) fn read(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let len = width_bytes(width);
        if let Some(i) = Self::flash_offset(address)
            && self.programmer.data_blocked(i)
        {
            self.dirty.flash = true;
            return Ok(0);
        }
        if address.is_multiple_of(len)
            && let Some(value) = self
                .peek_memory(address, len as usize)
                .or_else(|| engineering(address, len as usize))
        {
            return Ok(value);
        }
        self.read_mmio(address, width)
    }

    fn read_mmio(&mut self, address: u32, width: AccessWidth) -> Result<u32, BusError> {
        let target = self.check(address, width)?;
        if !self.enabled(target) {
            return Ok(0);
        }
        let off = address & 0x3fc;
        let (shift, mask) = lane(address, width);
        let Some(lanes) = Register::lanes(address, mask, &mut self.attention, || {
            target.register(address)
        }) else {
            return Ok(0);
        };
        // The decoded target already resolves bit-band aliases. A second decode at
        // every CPU boundary would charge unrelated reads for every serial window.
        let side_effect = match target {
            Target::Dfsdm => off >= 256 && matches!(off & 127, 24 | 28 | 48 | 52),
            Target::Rtc | Target::Crc => true,
            Target::Usb(_) => true,
            Target::Spi(_) => matches!(off, crate::spi::reg::SR | crate::spi::reg::DR),
            Target::I2c(_) => off == crate::i2c::reg::RXDR,
            Target::Adc => off == 0x30c || off & 255 == 0x40,
            Target::Usart(_) => off == RDR,
            Target::Tim(_) => (crate::tim::reg::CCR1..=crate::tim::reg::CCR4).contains(&off),
            _ => false,
        };
        if side_effect {
            self.read_generation = self.read_generation.wrapping_add(1);
        }
        let word = match target {
            Target::Dfsdm => {
                self.sync_timers();
                self.deadline.set(None);
                self.dirty.adc = true;
                self.dfsdm.read(off)
            }
            Target::Comp => self.comp.read(((off - 0x200) / 4) as usize),
            Target::Opamp => {
                if off & 15 == 0 {
                    self.adc.opamp[(off / 16) as usize]
                } else {
                    self.attention
                        .set_unsupported("unsupported OPAMP trim".into());
                    0
                }
            }
            Target::Dac => self.dac.read(off),
            Target::Adc => {
                if off == 0x30c || matches!(off & 255, 0x40 | 0x80..=0x8c) {
                    self.dirty.adc = true;
                    self.deadline.set(None);
                }
                self.adc.read(off, self.now)
            }
            Target::Tim(id) => {
                let (value, changed) = self.tim[id.index()].read_with_change(off, self.now);
                if changed {
                    self.timer_cache.events.invalidate(1 << id.index());
                    self.dirty.tim.insert(id);
                    self.deadline.set(None);
                }
                value
            }
            Target::Spi(id) => self.access_spi(id, off, lanes, None),
            Target::I2c(id) => self.access_i2c(id, off, lanes, None),
            Target::Dma(d) => self.read_dma(d, off),
            Target::Rtc => self.rtc_access(address, lanes, None),
            Target::Fmc => self.fmc.read(off).unwrap(),
            Target::Crc => {
                if self.rcc.gate(AHB1ENR, 12) {
                    self.crc
                        .read(mimop_stm32_common::ip::crc::Version::L4, off)
                        .unwrap_or_else(|reason| {
                            self.attention.set_unsupported(format!(
                                "unsupported STM32L476 {reason} at {address:#x}"
                            ));
                            0
                        })
                } else {
                    0
                }
            }
            Target::Lptim(i) => {
                if !self.lptim.configured() {
                    self.sync_lptim(self.now);
                }
                self.lptim.read(i, off, self.now)
            }
            Target::Iwdg => self.iwdg.read(off),
            Target::Can(o) => self.can_access(o, None),
            Target::Usb(a) => self.usb_access(a, lanes, None),
            Target::Wwdg => self.read_wwdg(off),
            Target::Rcc => self.rcc.read(off),
            Target::FlashIf => self.programmer.read(off),
            Target::Acr => self.acr,
            Target::Dbg(0) => DBGMCU_IDCODE,
            Target::Dbg(i) => self.dbg[i - 1],
            Target::Pwr if off == crate::pwr::reg::SR1 && self.rtc_lines() != 0 => {
                self.pwr.read(off) | (1 << 15)
            }
            Target::Pwr => self.pwr.read(off),
            Target::Exti => self.exti.read(off),
            Target::Syscfg => self.syscfg.read(off),
            Target::Gpio(id) if off == ASCR => self.ascr[id.index()] as u32,
            Target::Gpio(id) => self.gpio[id.index()].read_lanes(off, lanes),
            Target::Usart(id) if off != RDR => self.usart(id).config(off).unwrap_or(0),
            Target::Usart(id) => {
                let now = self.now;
                let v = self.usart_mut(id).read(off, now);
                self.serial_flow(false);
                v
            }
        };
        Ok((word & mask) >> shift)
    }
    pub(super) fn write(
        &mut self,
        address: u32,
        width: AccessWidth,
        value: u32,
    ) -> Result<(), BusError> {
        // RM0351 §2. All window ends are word-aligned.
        if address.is_multiple_of(width_bytes(width)) {
            if let Some(i) = Self::sram_offset(address, 1) {
                match width {
                    AccessWidth::Byte => self.sram[i] = value as u8,
                    AccessWidth::HalfWord => {
                        self.sram[i..i + 2].copy_from_slice(&(value as u16).to_le_bytes())
                    }
                    AccessWidth::Word => self.sram[i..i + 4].copy_from_slice(&value.to_le_bytes()),
                }
                return Ok(());
            }
            if let Some(i) = Self::flash_offset(address) {
                self.dirty.flash = true;
                self.programmer.store(
                    i,
                    width_bytes(width) as usize,
                    value,
                    self.now,
                    self.rcc.hclk_hz(),
                    &mut self.flash,
                );
                self.deadline.set(None);
                return Ok(());
            }
            if engineering(address, width_bytes(width) as usize).is_some() {
                return Err(BusError::ReadOnly { address });
            }
        }
        self.write_mmio(address, width, value)
    }

    fn write_mmio(&mut self, address: u32, width: AccessWidth, value: u32) -> Result<(), BusError> {
        let target = self.check(address, width)?;
        if !self.enabled(target) {
            return Ok(());
        }
        let off = address & 0x3fc;
        let (_, lanes) = lane(address, width);
        let Some((v, lanes)) = Register::write(address, value, lanes, &mut self.attention, || {
            target.register(address)
        }) else {
            return Ok(());
        };
        match target {
            Target::Dfsdm => {
                self.sync_timers();
                self.deadline.set(None);
                if let Err(e) = self.dfsdm.write(off, v, lanes, false) {
                    self.attention.set_unsupported(e.into());
                }
                self.refresh_filter_sources();
                self.analog_breaks();
                self.dirty.adc = true;
            }
            Target::Comp => {
                let i = ((off - 0x200) / 4) as usize;
                self.sync_timers();
                self.deadline.set(None);
                if !matches!((i, v >> 18 & 7), (_, 0) | (0, 1 | 2) | (1, 4)) {
                    self.attention
                        .set_unsupported("unsupported: COMP blanking".into());
                } else {
                    self.comp.write(i, v, lanes, 0x80df80fd | (i as u32) << 9);
                    self.update_comp();
                }
            }
            Target::Opamp => {
                let c = &mut self.adc.opamp[(off / 16) as usize];
                let value = merge(*c, v, lanes, 0x8000773f);
                if off & 15 != 0 || value & 0x5000 != 0 || value & 1 != 0 && value & 8 == 0 {
                    self.attention.set_unsupported(
                        "unsupported OPAMP trim, calibration or external feedback".into(),
                    );
                } else {
                    *c = value;
                }
            }
            Target::Dac => {
                self.dirty.tim.insert(crate::tim::TimId::Six);
                self.sync_timers();
                let div = self.rcc.hclk_hz() / self.rcc.pclk1_hz().max(1);
                if let Err(reason) = self.dac.write(
                    off,
                    v,
                    self.now,
                    div,
                    0x7ffd7ffd,
                    self.rcc.hclk_hz(),
                    super::dac_trigger,
                ) {
                    self.attention.set_unsupported(reason.into());
                }
                if off == 0 {
                    self.check_dac_clock();
                }
                self.adc.connect_dac(&self.dac);
                self.update_comp();
                self.deadline.set(None);
            }
            Target::Adc => {
                self.dirty.adc = true;
                if matches!(off & 255, 8 | 0x4c) {
                    self.sync_timers();
                }
                if let Err(reason) = self.adc.write(off, v, lanes, self.now, &self.rcc) {
                    self.attention
                        .set_unsupported(format!("STM32L476 {reason}"));
                }
            }
            Target::Tim(id) => self.write_timer(id, off, v, lanes),
            Target::Dma(d) => self.write_dma(d, off, v, lanes),
            Target::Rtc => {
                self.rtc_access(address, lanes, Some(v));
            }
            Target::Fmc => {
                if let Err(reason) = self.fmc.write_unbonded(off, v, lanes) {
                    self.attention
                        .set_unsupported(format!("unsupported STM32L476 {reason} at {address:#x}"));
                }
            }
            Target::Crc => {
                if self.rcc.gate(AHB1ENR, 12)
                    && let Err(reason) =
                        self.crc
                            .write(mimop_stm32_common::ip::crc::Version::L4, off, v, lanes)
                {
                    self.attention
                        .set_unsupported(format!("unsupported STM32L476 {reason} at {address:#x}"));
                }
            }
            Target::Lptim(i) => self.write_lptim(i, off, v, lanes),
            Target::Iwdg => self.write_iwdg(off, v, lanes),
            Target::Can(o) => {
                self.can_access(o, Some(v));
            }
            Target::Usb(a) => {
                self.usb_access(a, lanes, Some(v));
            }
            Target::Wwdg => self.write_wwdg(off, v, lanes),
            Target::Rcc => self.write_rcc(off, v, lanes),
            Target::Dbg(0) => {}
            Target::Dbg(i) => {
                self.dbg[i - 1] = merge(self.dbg[i - 1], v, lanes, DBG_MASKS[i - 1]);
                self.schedule_can();
            }
            Target::FlashIf => {
                self.dirty.flash = true;
                if let Some(reason) = self.programmer.write(
                    off,
                    v,
                    lanes,
                    self.now,
                    self.rcc.hclk_hz(),
                    self.flash.len(),
                ) {
                    self.attention.set_unsupported(reason.into())
                }
                if off == 24 {
                    self.flash_break(self.now);
                }
            }
            Target::Acr => {
                let old = self.acr;
                self.acr = merge(old, v, lanes, 0x6707);
                if (self.acr ^ old) & LATENCY != 0 {
                    self.check_limits();
                }
            }
            Target::Pwr => {
                let old = self.pwr.read(CR1);
                let lanes = if off == crate::pwr::reg::CR2 && self.syscfg.read(0x1c) & 4 != 0 {
                    lanes & !15
                } else {
                    lanes
                };
                self.pwr.write(off, v, lanes, self.now);
                if (self.pwr.read(CR1) ^ old) & (LPR | VOS) != 0 {
                    self.check_limits();
                }
            }
            Target::Exti => {
                self.exti.write(off, v, lanes);
                self.dirty.exti |= matches!(off, IMR1 | SWIER1 | PR1);
                if off == IMR1 {
                    self.dirty.all_usarts();
                }
            }
            Target::Syscfg => {
                if off == 0x30 && v & lanes & 1 != 0 {
                    self.attention
                        .set_unsupported("STM32L476RG VREF+ is bonded to VDDA".into());
                }
                self.syscfg.write(off, v, lanes);
                if off == 0x1c {
                    self.flash_break(self.now);
                }
                if off == MEMRMP && self.programmer.deadline().is_some() {
                    self.attention
                        .set_unsupported("STM32L476 MEMRMP during flash operation".into());
                } else if off == MEMRMP {
                    self.remap_flash(self.syscfg.read(MEMRMP) & 256 != 0);
                }
                if off == MEMRMP && self.syscfg.read(MEMRMP) & 7 != 0 {
                    self.attention
                        .set_unsupported("unsupported STM32L476 MEMRMP remap".into());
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
            Target::Spi(id) => {
                self.access_spi(id, off, lanes, Some(v));
            }
            Target::I2c(id) => {
                self.access_i2c(id, off, lanes, Some(v));
            }
            Target::Usart(id) => {
                self.usart_rtc_events.invalidate(1 << id.index());
                self.dirty.usart(id);
                let u = &mut self.usart[id.index()];
                u.write(off, v, lanes, self.now);
                if let Some(reason) = u.unsupported() {
                    self.attention
                        .set_unsupported(format!("unsupported STM32L476 {} {reason}", id.name()));
                }
            }
        }
        if let Target::Usart(id) = target
            && (off == crate::usart::reg::CR3 || self.usart(id).modem_enabled())
        {
            self.serial_flow(false);
        }
        if matches!(target, Target::Rcc | Target::Pwr | Target::Gpio(_)) {
            self.schedule_usb();
            if !matches!(target, Target::Gpio(_)) || matches!(off, 0 | 0x20 | 0x24) {
                self.schedule_can();
            }
        }
        self.deadline.set(None);
        Ok(())
    }
}
// DS10198 electronic signature. TS_CAL2 adds 80 C at 2.5 mV/C to TS_CAL1.
#[cold]
fn engineering(a: u32, width: usize) -> Option<u32> {
    if !(0x1fff7590..=0x1fff75e1).contains(&a) || !(1..=4).contains(&width) {
        return None;
    }
    let (word, len): (u32, usize) = match a & !3 {
        0x1fff7590 => (0x00120034, 4),
        0x1fff7594 => (0x35375108, 4),
        0x1fff7598 => (0x31343732, 4),
        0x1fff75a8 => (crate::adc::TS_CAL1 | 1654 << 16, 4),
        0x1fff75c8 if a >= 0x1fff75ca => (1308 << 16, 4),
        0x1fff75e0 => (1024, 2),
        _ => return None,
    };
    let pos = (a & 3) as usize;
    (pos + width <= len).then(|| word >> (8 * pos) & (u32::MAX >> (32 - 8 * width)))
}
fn lane(a: u32, width: AccessWidth) -> (u32, u32) {
    let shift = (a & 3) * 8;
    (shift, (!0u32 >> (32 - width_bytes(width) * 8)) << shift)
}
impl V7mBus for Stm32l476Bus {
    const BOOT_ALIAS_SIZE: u32 = Self::FLASH_SIZE;
    #[inline(always)]
    fn peripheral_alias(a: u32) -> Option<(u32, u32)> {
        mimop_stm32_common::bus::peripheral_alias(a)
    }
    const FLASH_BASE: u32 = m::FLASH_BASE;
    const FLASH_SIZE: u32 = m::FLASH_SIZE;
    const SRAM_BASE: u32 = m::SRAM_BASE;
    const SRAM_SIZE: u32 = m::SRAM_SIZE;
    fn sram_bank_mut(&mut self, _: usize) -> Option<&mut [u8]> {
        Some(&mut self.sram)
    }
    const FLASH_STORE_MMIO: bool = true;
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
    type ReadMark = u64;
    fn read_mark(&self) -> u64 {
        self.read_generation
    }
    fn read_needs_boundary(&self, mark: u64, _: u32) -> bool {
        self.read_generation != mark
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
        self.peek_memory(address, 2).map(|x| x as u16)
    }

    fn probe(
        &self,
        _: &(),
        address: u32,
        width: AccessWidth,
        _: BusAccessKind,
    ) -> Result<(), BusError> {
        if address.is_multiple_of(width_bytes(width))
            && (Self::sram_offset(address, 1).is_some()
                || Self::flash_offset(address).is_some()
                || engineering(address, width_bytes(width) as usize).is_some())
        {
            return Ok(());
        }
        self.check(address, width).map(|_| ())
    }
}

#[cfg(test)]
#[test]
fn multiword_sram2_respects_both_cpu_windows() {
    use crate::{cpu_bus::CpuBus, scs::Scs};

    let mut bus = Stm32l476Bus::new(false);
    let mut scs = Scs::new();
    let mut cpu = CpuBus::new(&mut bus, &mut scs, true);
    let words = [0x1122_3344, 0xaabb_ccdd];
    let mut out = [0; 2];
    assert!(cpu.write_words_fast(&(), m::SRAM2_ALIAS_BASE - 4, &words));
    assert_eq!(cpu.read32(&(), m::SRAM2_BASE), Ok(words[1]));
    cpu.write32(&(), m::SRAM2_BASE, words[0]).unwrap();
    assert!(cpu.read_words_fast(&(), m::SRAM2_ALIAS_BASE - 4, &mut out));
    assert_eq!(out, [words[0]; 2]);

    // The lower mapping lies inside the default flash-store window.
    assert!(!cpu.read_words_fast(&(), m::SRAM2_BASE, &mut out));
    assert_eq!(out, [words[0]; 2]);
    assert!(!cpu.write_words_fast(&(), m::SRAM2_BASE, &words));
    assert_eq!(cpu.read32(&(), m::SRAM2_ALIAS_BASE + 4), Ok(0));
}
