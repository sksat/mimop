pub(crate) use mimop_cortex_m::v7m::poll_ff::{Backoff, fast_forward};

#[cfg(test)]
mod tests {
    use crate::{bus::Stm32l476Bus, memory_map::*, scs::Scs};
    use mimop::{
        bus::{AccessWidth::Word, BusAccessor},
        time::Tick,
    };
    use mimop_cortex_m::v7m::poll_ff::{is_poll_register, poll_value};

    #[test]
    fn idempotent_registers_match_real_reads() {
        // RM0351 and STM32L476.svd. RDR consumes RXNE even on subword reads.
        let mut bus = Stm32l476Bus::new(true);
        let mut scs = Scs::new();
        for (off, v) in [
            (0x48, 3),
            (0x4c, 1 | 1 << 13),
            (0x58, 0x1006003f),
            (0x5c, 1),
            (0x60, 1 << 14),
        ] {
            bus.write32(&(), RCC_BASE + off, v).unwrap();
        }
        bus.write32(&(), GPIOA_BASE + 20, 0x55aa).unwrap();
        let mut regs = vec![
            RCC_BASE,
            RCC_BASE + 8,
            RCC_BASE + 0x90,
            RCC_BASE + 0x94,
            PWR_BASE + 20,
            FLASH_INTERFACE_BASE,
            GPIOA_BASE + 16,
            GPIOA_BASE + 20,
        ];
        regs.push(ADC_COMMON_BASE);
        for base in [ADC1_BASE, ADC2_BASE, ADC3_BASE] {
            regs.extend([base, base + 8]);
            assert!(poll_value(&bus, &scs, base + 64, Word, Tick(0)).is_none());
        }
        for base in [
            USART1_BASE,
            USART2_BASE,
            USART3_BASE,
            LPUART1_BASE,
            UART4_BASE,
            UART5_BASE,
        ] {
            regs.push(base + 0x1c);
            assert!(poll_value(&bus, &scs, base + 0x24, Word, Tick(0)).is_none());
        }
        for base in [DMA1_BASE, DMA2_BASE] {
            regs.push(base);
            regs.extend((0..7).map(|i| base + 12 + 20 * i));
        }
        for base in [
            TIM2_BASE, TIM3_BASE, TIM4_BASE, TIM5_BASE, TIM6_BASE, TIM7_BASE,
        ] {
            regs.extend([base + 16, base + 36]);
        }
        for a in regs {
            assert!(is_poll_register(&bus, a, Word), "{a:#x}");
            let (value, until) = poll_value(&bus, &scs, a, Word, Tick(0)).unwrap();
            assert!(until > Tick(0));
            for _ in 0..2 {
                assert_eq!(bus.read32(&(), a), Ok(value));
            }
        }
        for a in [
            GPIOA_BASE + 28,
            DMA1_BASE + 4,
            TIM2_BASE + 52,
            RCC_BASE + 0x58,
            PWR_BASE,
        ] {
            assert!(!is_poll_register(&bus, a, Word));
            assert!(poll_value(&bus, &scs, a, Word, Tick(0)).is_none());
        }
        scs.write_at(0xe000_e014, 1, 0).unwrap();
        scs.write_at(0xe000_e010, 5, 0).unwrap();
        assert_eq!(
            poll_value(&bus, &scs, 0xe000_e010, Word, Tick(0)),
            Some((5, Tick(2)))
        );
        assert!(poll_value(&bus, &scs, 0xe000_e010, Word, Tick(2)).is_none());
    }
}
