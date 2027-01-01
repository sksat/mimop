//! RM0433 §2.3. Only the block identity is static. Register availability
//! can depend on device state and must be checked on each access.
use super::*;
use mimop::bus::width_bytes;
use mimop_stm32_common::ip::fdcan::Fdcan;

pub(super) const FDCAN_RAM: u32 = 0x4000_ac00;

#[derive(Clone, Copy)]
pub(super) enum Block {
    Hole,
    Adc(crate::adc::Block),
    Tim(TimId),
    Sai(usize),
    Spdif,
    Spi(SpiId),
    I2c(I2cId),
    Usart(UsartId),
    Dma(usize),
    Mux,
    Eth,
    Gpio(usize),
    Exti,
    Syscfg,
    Rcc,
    Pwr,
    Bdma,
    Mux2,
    Mdma,
    Dma2d,
    Flash,
    Fmc,
    QuadSpi,
    Rng,
    Opamp,
    Comp,
    Vref,
    Dfsdm,
    Dac,
    Hrtim,
    Rtc,
    Ramecc(usize),
    Hash,
    Cryp,
    Dbg,
    Axi,
    Signature,
    Crc,
    Wwdg,
    Iwdg,
    Lptim(usize),
    Usb(usize),
    Fdcan(usize),
    FdcanRam,
}

impl Block {
    #[inline(always)]
    pub(super) fn lookup(address: u32) -> Self {
        use Block::*;
        static D2: [Block; 256] = page(0x4000_0000);
        static D3: [Block; 256] = page(0x5800_0000);
        let slot = ((address >> 10) & 255) as usize;
        match address & !0x3ff {
            0x4000_0000..=0x4003_ffff => D2[slot],
            0x4004_0000..=0x4004_ffff => Usb(0),
            0x4008_0000..=0x4008_ffff => Usb(1),
            0x5000_3000 => Wwdg,
            0x5200_9000 => Ramecc(0),
            0x4802_3000 => Ramecc(1),
            0x5802_7000 => Ramecc(2),
            0x5800_0000..=0x5803_ffff => D3[slot],
            0x5200_1000 | 0x5200_1400 | 0x5200_1800 => Dma2d,
            0x5200_0000 | 0x5200_0400 => Mdma,
            m::FLASH_INTERFACE_BASE => Flash,
            m::FMC_BASE => Fmc,
            m::QUADSPI_BASE => QuadSpi,
            HASH_BASE => Hash,
            CRYP_BASE => Cryp,
            m::RNG_BASE => Rng,
            m::DBGMCU_BASE => Dbg,
            0x5100_0000..=0x510f_ffff => Axi,
            0x1ff1_ec00 | 0x1ff1_e800 => Signature,
            _ => Hole,
        }
    }
}

// Dense APB/AHB windows share one compile-time map, one entry per KiB.
const fn page(start: u32) -> [Block; 256] {
    use Block::*;
    use m::*;
    let mut blocks = [Hole; 256];
    let mut i = 0;
    while i < blocks.len() {
        let base = start + (i as u32 * 1024);
        blocks[i] = match base {
            0x4000_0000 => Tim(TimId::Tim2),
            0x4000_0400 => Tim(TimId::Tim3),
            0x4000_0800 => Tim(TimId::Tim4),
            0x4000_0c00 => Tim(TimId::Tim5),
            0x4000_1000 => Tim(TimId::Tim6),
            0x4000_1400 => Tim(TimId::Tim7),
            0x4000_1800 => Tim(TimId::Tim12),
            0x4000_1c00 => Tim(TimId::Tim13),
            0x4000_2000 => Tim(TimId::Tim14),
            0x4001_0000 => Tim(TimId::Tim1),
            0x4001_0400 => Tim(TimId::Tim8),
            0x4001_4000 => Tim(TimId::Tim15),
            0x4001_4400 => Tim(TimId::Tim16),
            0x4001_4800 => Tim(TimId::Tim17),
            0x4001_7000 => Dfsdm,
            0x4000_7400 => Dac,
            0x4000_a000 | 0x4000_a400 | 0x4000_a800 => Fdcan(((base - 0x4000_a000) >> 10) as usize),
            FDCAN_RAM..0x4000_d400 => FdcanRam,
            0x4001_7400 => Hrtim,
            0x5802_4c00 => Crc,
            0x4000_2400 => Lptim(0),
            0x5800_2400 => Lptim(1),
            0x5800_2800 => Lptim(2),
            0x5800_2c00 => Lptim(3),
            0x5800_3000 => Lptim(4),
            0x4000_9000 => Opamp,
            0x5800_3800 => Comp,
            0x5800_3c00 => Vref,
            0x5800_4800 => Iwdg,
            0x40015800 => Sai(0),
            0x40015c00 => Sai(1),
            0x40016000 => Sai(2),
            0x58005400 => Sai(3),
            0x40004000 => Spdif,
            SPI1_BASE => Spi(SpiId::Spi1),
            SPI2_BASE => Spi(SpiId::Spi2),
            SPI3_BASE => Spi(SpiId::Spi3),
            SPI4_BASE => Spi(SpiId::Spi4),
            SPI5_BASE => Spi(SpiId::Spi5),
            SPI6_BASE => Spi(SpiId::Spi6),
            I2C1_BASE => I2c(I2cId::I2c1),
            I2C2_BASE => I2c(I2cId::I2c2),
            I2C3_BASE => I2c(I2cId::I2c3),
            I2C4_BASE => I2c(I2cId::I2c4),
            USART1_BASE => Usart(UsartId::Usart1),
            USART2_BASE => Usart(UsartId::Usart2),
            USART3_BASE => Usart(UsartId::Usart3),
            UART4_BASE => Usart(UsartId::Uart4),
            UART5_BASE => Usart(UsartId::Uart5),
            USART6_BASE => Usart(UsartId::Usart6),
            UART7_BASE => Usart(UsartId::Uart7),
            UART8_BASE => Usart(UsartId::Uart8),
            LPUART1_BASE => Usart(UsartId::Lpuart1),
            0x4002_2000 => Adc(crate::adc::Block::Adc12),
            0x5802_6000 => Adc(crate::adc::Block::Adc3),
            DMA1_BASE => Dma(0),
            DMA2_BASE => Dma(1),
            DMAMUX1_BASE => Mux,
            eth::BASE..=0x4002_93ff => Eth,
            GPIOA_BASE..=0x5802_2bff => Gpio(((base - GPIOA_BASE) >> 10) as usize),
            EXTI_BASE => Exti,
            SYSCFG_BASE => Syscfg,
            RCC_BASE => Rcc,
            0x5800_4000 => Rtc,
            PWR_BASE => Pwr,
            BDMA_BASE => Bdma,
            DMAMUX2_BASE => Mux2,
            _ => Hole,
        };
        i += 1;
    }
    blocks
}

impl Stm32h743Bus {
    #[inline(never)]
    pub(super) fn check(&self, address: u32, width: AccessWidth) -> Result<Target, BusError> {
        Ok(match self.check_memory(address, width)? {
            Some(_) => Target::Memory,
            None => self.check_peripheral(address, width_bytes(width))?,
        })
    }
    #[inline(always)]
    pub(super) fn check_memory(
        &self,
        address: u32,
        width: AccessWidth,
    ) -> Result<Option<(usize, usize)>, BusError> {
        let len = width_bytes(width);
        if !address.is_multiple_of(len) {
            return Err(BusError::Alignment { address, width });
        }
        // Naturally aligned accesses cannot straddle the end of the 128 KiB TCM.
        let offset = address.wrapping_sub(m::DTCM_BASE);
        if offset < 128 * 1024 {
            return Ok(Some((m::DTCM, offset as usize)));
        }
        if address >= 0x4000_0000 {
            return Ok(None);
        }
        Ok(m::window(address, len))
    }

    /// Never returns [`Target::Memory`].
    #[inline(always)]
    pub(super) fn check_peripheral(&self, address: u32, len: u32) -> Result<Target, BusError> {
        let offset = address & 0x3fc;
        let unmapped = BusError::Unmapped { address };
        Ok(match Block::lookup(address) {
            Block::Usb(i) => Target::Usb(i, address & 65535),
            Block::Fdcan(i) if Fdcan::implemented(i, offset) => Target::Fdcan(i),
            Block::FdcanRam => Target::FdcanRam,
            Block::Wwdg if offset < 12 => Target::Wwdg,
            Block::Lptim(i) if offset < 32 || (36..40).contains(&offset) => Target::Lptim(i),
            Block::Iwdg if offset < 20 => Target::Iwdg,
            Block::Crc => Target::Crc,
            Block::Tim(id) if offset <= 0x68 => Target::Tim(id),
            Block::Sai(i) if offset <= 64 || matches!(i, 0 | 3) && offset <= 72 => Target::Sai(i),
            Block::Spdif if offset <= 24 => Target::Spdif,
            Block::Spi(id) if offset <= crate::spi::reg::I2SCFGR => Target::Spi(id),
            Block::I2c(id) if offset <= crate::i2c::reg::TXDR => Target::I2c(id),
            Block::Usart(id) if offset <= usart::reg::PRESC => Target::Usart(id),
            Block::Dma2d if address & 0xffc <= 0x4c || address & 0xc00 != 0 => Target::Dma2d,
            Block::Mdma if mdma::implemented(address & 0xffc) => Target::Mdma,
            Block::Bdma if offset <= 0xa4 => Target::Bdma,
            Block::Mux2 if matches!(offset, 0..=0x1c | 0x80 | 0x84 | 0x100..=0x11c | 0x140 | 0x144) => {
                Target::Mux2
            }
            Block::Dma(i) if offset <= mimop_stm32_common::ip::dma::reg::STREAM_LAST => {
                Target::Dma(i)
            }
            Block::Mux if matches!(offset, 0..=0x3c | 0x80 | 0x84 | 0x100..=0x11c | 0x140 | 0x144) => {
                Target::Mux
            }
            Block::QuadSpi if offset <= 48 && (offset != 32 || address & 3 == 0) => Target::QuadSpi,
            Block::Fmc if self.fmc.read(offset).is_some() => Target::Fmc,
            Block::Cryp
                if self.security.is_some()
                    && len == 4
                    && mimop_stm32_common::ip::cryp::implemented(offset) =>
            {
                Target::Security(CRYP)
            }
            Block::Hash
                if self.security.is_some()
                    && len == 4
                    && mimop_stm32_common::ip::hash::implemented(offset) =>
            {
                Target::Security(HASH)
            }
            // RM0433 §25.4.5 lists word accesses only, but shipping HAL and
            // Zephyr firmware reads DR through narrower DMA transfers. Only the
            // low lane pops a conversion.
            Block::Adc(b)
                if len == 4 || matches!(address, 0x4002_2040 | 0x4002_2140 | 0x5802_6040) =>
            {
                Target::Adc(b)
            }
            Block::Ramecc(i)
                if len == 4 && ramecc::Ramecc::implemented(offset, ramecc::COUNTS[i])
                // RM0433 §§3.2, 3.4.6. Only AXI SRAM and ITCM have a high word.
                && (offset % 32 != 16 || (i == 0 && matches!(offset,0x30|0x50))) =>
            {
                Target::Ramecc(i)
            }
            // RM0433 §46.3.8. The RTC APB interface accepts words.
            Block::Rtc if mimop_stm32_common::ip::rtc_v2::H7.implemented(offset) => Target::Rtc,
            Block::Hrtim if offset < 0x300 && offset % 128 <= 0x68 || offset >= 0x380 => {
                Target::Hrtim
            }
            Block::Opamp if offset <= 0x1c => Target::Opamp,
            Block::Comp if offset <= 16 => Target::Comp,
            Block::Vref if offset <= 4 => Target::Vref,
            Block::Dfsdm if offset < 0x300 => Target::Dfsdm,
            Block::Dac if offset <= 0x4c => Target::Dac,
            Block::Rng if offset <= 8 => Target::Rng,
            Block::Rcc if self.rcc.read(offset).is_some() => Target::Rcc,
            Block::Pwr if self.pwr.read(offset).is_some() => Target::Pwr,
            Block::Flash if self.flash_if.read(offset).is_some() => Target::Flash,
            Block::Dbg if self.dbg.read(offset).is_some() => Target::Dbg,
            Block::Exti if self.exti.read(offset).is_some() => Target::Exti,
            Block::Syscfg if syscfg::implemented(offset) => Target::Syscfg,
            Block::Gpio(i) if offset <= 0x24 => Target::Gpio(i),
            Block::Eth => Target::Eth(eth::decode(address).ok_or(unmapped)?),
            Block::Axi => Target::Axi(crate::axi::decode(address - 0x5100_0000).ok_or(unmapped)?),
            Block::Signature => Target::Signature(
                signature::read(self.part(), address, len as usize).ok_or(unmapped)?,
            ),
            _ => return Err(unmapped),
        })
    }
}

#[test]
fn apb_decode_matches_only_instance_bases() {
    for base in (0x4000_0000..0x4002_0000)
        .step_by(1024)
        .chain((0x5800_0000..0x5801_0000).step_by(1024))
    {
        assert_eq!(
            if let Block::Tim(id) = Block::lookup(base) {
                Some(id)
            } else {
                None
            },
            TimId::ALL.into_iter().find(|id| id.base() == base)
        );
        assert_eq!(
            if let Block::Usart(id) = Block::lookup(base) {
                Some(id)
            } else {
                None
            },
            UsartId::ALL.into_iter().find(|id| id.base() == base)
        );
    }
}

#[test]
fn peripheral_decode_sweep() {
    // FNV-1a fingerprints from the original chained decoder, plus the
    // ADCs, COMP, CRC, DAC, DFSDM, DMA2D, OPAMP, HRTIM, RTC, RAMECC, OTG1/2 and C2_AHB3ENR at 0x58024594. Each accepted address includes its
    // width and full target, so holes and aliases matter.
    let bus = Stm32h743Bus::new(None, false);
    // RM0433 §§2.1.3, 16.4.6, 46.3.8: narrow requests to the DAC
    // and RTC reach their word interfaces via the APB bridge.
    for address in [0x4000_7400, 0x5800_4000] {
        for width in [AccessWidth::Byte, AccessWidth::HalfWord] {
            assert!(matches!(
                bus.check(address, width),
                Ok(Target::Dac | Target::Rtc)
            ));
        }
    }
    // RM0433 §51.3 and Tables 441 and 447. Only SAI1 and SAI4 include PDM.
    for (i, base) in [0x4001_5800, 0x4001_5c00, 0x4001_6000, 0x5800_5400]
        .into_iter()
        .enumerate()
    {
        let last = if matches!(i, 0 | 3) { 0x48 } else { 0x40 };
        for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
            for offset in (0..=last).step_by(4) {
                assert!(matches!(bus.check(base+offset,width),Ok(Target::Sai(id)) if id==i));
            }
            assert!(matches!(
                bus.check(base + last + 4, width),
                Err(BusError::Unmapped { .. })
            ));
        }
    }
    for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
        for offset in (0..=0x18).step_by(4) {
            assert!(matches!(
                bus.check(0x4000_4000 + offset, width),
                Ok(Target::Spdif)
            ));
        }
        assert!(matches!(
            bus.check(0x4000_401c, width),
            Err(BusError::Unmapped { .. })
        ));
    }
    let hashes = [0x1ff, 0x400, 0x480, 0x500, 0x510, 0x520, 0x580, 0x5c0].map(|window| {
        let base = window << 20;
        let mut hash = 0xcbf29ce484222325u64;
        for address in (base - 4..=base + 0x100000).step_by(4) {
            for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
                match bus.check(address, width) {
                    Ok(target) => {
                        let target = match bus.check_memory(address, width) {
                            Ok(Some((i, index))) => format!("Memory({i}, {index})"),
                            _ => format!("{target:?}"),
                        };
                        for byte in format!("{address:x}/{width:?}/{target}\n").bytes() {
                            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                        }
                    }
                    Err(BusError::Unmapped { address: a }) if a == address => {}
                    Err(e) => panic!("{address:x}: {e:?}"),
                }
            }
        }
        hash
    });
    assert_eq!(
        hashes,
        [
            11040956011032562894,
            7068738447925909852,
            12326479890756095719,
            9166050843357416291,
            9822214828889278748,
            8424855848800501790,
            17414660768932774688,
            5475700978508926192
        ]
    );
}
