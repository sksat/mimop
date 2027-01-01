pub(crate) use mimop_cortex_m::v7m::poll_ff::{Backoff, fast_forward};

#[cfg(test)]
mod tests {
    use crate::{bus::Stm32f411Bus, scs::Scs};
    use mimop::bus::BusAccessor;
    use mimop::{bus::AccessWidth, time::Tick};
    use mimop_cortex_m::v7m::poll_ff::is_poll_register;
    use mimop_cortex_m::v7m::poll_ff::poll_value;

    use crate::{cpu_bus::CpuBus, memory_map as m};

    #[test]
    fn peripheral_bitband_poll_value_matches_cpu_read() {
        // RM0383 §§2.2.2, 13.4.5, 19.6: the alias transfer width controls
        // the underlying register access before the selected bit is returned.
        let mut bus = Stm32f411Bus::new(None);
        bus.write32(&(), m::RCC_BASE + 0x30, (1 << 22) | (1 << 21) | 0x1f)
            .unwrap();
        bus.write32(&(), m::RCC_BASE + 0x40, (1 << 28) | (1 << 17) | 0x1f)
            .unwrap();
        bus.write32(&(), m::RCC_BASE + 0x44, (1 << 21) | (1 << 5) | (1 << 4) | 1)
            .unwrap();
        let mut scs = Scs::new();
        let mut bases = Vec::new();
        for tim in crate::tim::TimId::ALL {
            for offset in (0..=crate::tim::reg::OR).step_by(4) {
                if offset != crate::tim::reg::EGR {
                    bases.push(tim.base() + offset);
                }
            }
        }
        for usart in crate::usart::UsartId::F411 {
            for offset in [0, 8, 12, 16, 20] {
                bases.push(usart.base() + offset);
            }
        }
        for gpio in [
            m::GPIOA_BASE,
            m::GPIOB_BASE,
            m::GPIOC_BASE,
            m::GPIOD_BASE,
            m::GPIOE_BASE,
            m::GPIOH_BASE,
        ] {
            bases.extend([gpio + 0x10, gpio + 0x14]);
        }
        bases.extend([
            m::RCC_BASE,
            m::RCC_BASE + 4,
            m::RCC_BASE + 8,
            m::PWR_BASE + 4,
            m::FLASH_INTERFACE_BASE,
        ]);
        for dma in [m::DMA1_BASE, m::DMA2_BASE] {
            bases.extend([dma, dma + 4]);
            for stream in 0..8 {
                bases.extend([dma + 0x10 + stream * 0x18, dma + 0x14 + stream * 0x18]);
            }
        }
        for base in bases {
            for bit in 0..32 {
                let address = 0x4200_0000 + ((base - 0x4000_0000) << 5) + bit * 4;
                for width in [AccessWidth::Byte, AccessWidth::HalfWord, AccessWidth::Word] {
                    let expected = poll_value(&bus, &scs, address, width, Tick(0));
                    assert_eq!(is_poll_register(&bus, address, width), expected.is_some());
                    let mut cpu_bus = CpuBus::new(&mut bus, &mut scs, true);
                    let actual = match width {
                        AccessWidth::Byte => cpu_bus.read8(&(), address).unwrap() as u32,
                        AccessWidth::HalfWord => cpu_bus.read16(&(), address).unwrap() as u32,
                        AccessWidth::Word => cpu_bus.read32(&(), address).unwrap(),
                    };
                    if let Some(reason) = bus.take_unsupported() {
                        assert!(reason.contains("word access"));
                        assert!(expected.is_none());
                    } else {
                        assert_eq!(expected.unwrap().0, actual, "{base:#x} bit {bit} {width:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn systick_countflag_one_is_not_pollable() {
        // RM0383 §10.1.1: an application CSR read clears COUNTFLAG.
        let bus = Stm32f411Bus::new(None);
        let mut scs = Scs::new();
        scs.write_at(0xe000_e014, 1, 0).unwrap();
        scs.write_at(0xe000_e010, 5, 0).unwrap();
        assert_eq!(
            poll_value(&bus, &scs, 0xe000_e010, AccessWidth::Word, Tick(0))
                .unwrap()
                .0,
            scs.read_at(0xe000_e010, 0).unwrap()
        );
        assert_eq!(
            poll_value(&bus, &scs, 0xe000_e010, AccessWidth::Word, Tick(0))
                .unwrap()
                .0
                & (1 << 16),
            0
        );
        assert!(poll_value(&bus, &scs, 0xe000_e010, AccessWidth::Word, Tick(2)).is_none());
        assert!(poll_value(&bus, &scs, 0xe000_e018, AccessWidth::Word, Tick(0)).is_none());
    }
}
