use mimop::bus::BusAccessor;
use mimop_stm32l476::{
    bus::Stm32l476Bus,
    gpio::{GpioPort, PortId},
    memory_map::*,
    nvic::*,
    rcc::reg::*,
    silicon_map::*,
    usart::UsartId,
};
use roxmltree::Node;

#[test]
fn all_slaves_and_vectors() {
    let doc = document();
    let mut bases = vec![];
    let mut names = [None; IRQ_COUNT];
    let mut mask = [0; 3];
    for node in doc
        .descendants()
        .filter(|n| n.has_tag_name("peripheral") || n.has_tag_name("interrupt"))
    {
        if node.has_tag_name("interrupt") {
            let i = field(node, "value").parse::<usize>().unwrap();
            // RM0351 Interrupts and events excludes the shared L4 SVD's CRS vector on L476.
            if (field(node, "name"), i) == ("CRS", 82) {
                continue;
            }
            names[i] = Some(field(node, "name"));
            mask[i / 32] |= 1 << (i % 32);
        } else {
            let base = hex(node, "baseAddress");
            bases.push((base, field(node, "name")));
        }
    }
    bases.sort();
    assert_eq!(bases, PERIPHERAL_BASES);
    assert_eq!(names, IRQ_NAMES);
    assert_eq!(mask, IMPLEMENTED);
    let mut bus = Stm32l476Bus::new(true);
    for (base, name) in bases {
        assert_eq!(
            bus.read32(&(), base).is_err(),
            unmodelled_slave(base),
            "{name}"
        );
    }
}

#[test]
fn channel_selector_and_counter_widths() {
    let mut b = Stm32l476Bus::new(true);
    b.write32(&(), RCC_BASE + 0x48, 3).unwrap();
    b.write32(&(), RCC_BASE + 0x58, 63).unwrap();
    b.write32(&(), RCC_BASE + APB2ENR, 0x72800).unwrap();
    for d in [DMA1_BASE, DMA2_BASE] {
        b.write32(&(), d + 0xa8, !0).unwrap();
        assert_eq!(b.read32(&(), d + 0xa8), Ok(0x0fff_ffff));
    }
    // SVD derivedFrom TIM2 also covers the narrower TIM3 and TIM4.
    for t in [
        TIM2_BASE, TIM3_BASE, TIM4_BASE, TIM5_BASE, TIM6_BASE, TIM7_BASE, TIM1_BASE, TIM8_BASE,
        TIM15_BASE, TIM16_BASE, TIM17_BASE,
    ] {
        b.write32(&(), t + 0x2c, !0).unwrap();
        assert_eq!(
            b.read32(&(), t + 0x2c),
            Ok(if matches!(t, TIM2_BASE | TIM5_BASE) {
                !0
            } else {
                0xffff
            })
        );
    }
}

fn field<'a>(node: Node<'a, '_>, key: &str) -> &'a str {
    node.children()
        .find(|c| c.has_tag_name(key))
        .unwrap()
        .text()
        .unwrap()
        .trim()
}

fn hex(node: Node<'_, '_>, key: &str) -> u32 {
    let value = field(node, key);
    let digits = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .unwrap();
    u32::from_str_radix(digits, 16).unwrap()
}

fn svd_mask(reg: Node<'_, '_>) -> u32 {
    reg.descendants()
        .filter(|f| f.has_tag_name("field"))
        .fold(0, |mask, f| {
            let access = [f, reg]
                .into_iter()
                .find_map(|n| n.children().find(|c| c.has_tag_name("access"))?.text());
            if access == Some("read-only") {
                return mask;
            }
            let width = field(f, "bitWidth").parse::<u32>().unwrap();
            let shift = field(f, "bitOffset").parse::<u32>().unwrap();
            mask | (u32::MAX >> (32 - width)) << shift
        })
}

fn expected_reset(block: &str, name: &str, reset: u32) -> u32 {
    match (block, name) {
        // RM0351 ADC powers up in deep-power-down despite the SVD zero reset.
        ("ADC1" | "ADC2" | "ADC3", "CR") => 1 << 29,
        // RM0351 §18.7.4 disables the queue after reset.
        ("ADC1" | "ADC2" | "ADC3", "CFGR") => 1 << 31,
        // RM0351 GPIO resets ordinary pins to analog and retains the debug alternate functions.
        ("GPIOA", "MODER") => 0xabff_ffff,
        ("GPIOB", "MODER") => 0xffff_febf,
        ("GPIOC" | "GPIOD" | "GPIOE" | "GPIOF" | "GPIOG" | "GPIOH", "MODER") => !0,
        // RM0351 GPIO assigns very high speed only to PA13.
        ("GPIOA", "OSPEEDR") => 0x0c00_0000,
        ("GPIOB", "OSPEEDR") => 0,
        // RM0351 GPIO IDR samples the debug pins' reset pull-ups.
        ("GPIOA", "IDR") => 0xa000,
        ("GPIOB", "IDR") => 0x10,
        // RM0351 Debug support identifies revision 4 of the L476.
        ("DBGMCU", "IDCODE") => 0x1007_6415,
        // RM0351 USART and LPUART reserve ISR bit 25 on these non-FIFO instances.
        ("USART1" | "USART2" | "USART3" | "UART4" | "UART5" | "LPUART1", "ISR") => {
            reset & !(1 << 25)
        }
        _ => reset,
    }
}

fn expected_mask(block: &str, name: &str, mask: u32) -> Option<u32> {
    Some(match (block, name) {
        // RM0351 table 251 excludes smartcard and synchronous fields inherited from USART1 in the SVD.
        ("UART4" | "UART5", "CR1") => mask & !(1 << 27),
        ("UART4" | "UART5", "CR2") => mask & !0xf00,
        // RM0351 USART_CR3 also defines UCESM on Stop-capable UARTs.
        ("UART4" | "UART5", "CR3") => (mask & !0x10e0030) | (1 << 23),
        ("UART4" | "UART5", "GTPR") => mask & 0xff,
        ("UART4" | "UART5", "RTOR") => mask & 0xffffff,
        ("UART4" | "UART5", "ICR") => mask & !(1 << 12),
        // RM0351 RCC allows software to select MCOPRE.
        ("RCC", "CFGR") => mask | 7 << 28,
        // RM0351 RCC reserves DMA2D on L476.
        ("RCC", "AHB1RSTR" | "AHB1ENR" | "AHB1SMENR") => mask & !(1 << 17),
        // RM0351 RCC defines RMVF as a clear command.
        ("RCC", "CSR") => mask & !(1 << 23),
        // RM0351 SYSCFG reserves MEMRMP bit 3 on L476.
        ("SYSCFG", "MEMRMP") => mask & !8,
        // RM0351 Flash cache reset commands have no persistent state in the model.
        ("FLASH", "ACR") => mask & !0x1800,
        // RM0351 PWR and EXTI clear pending flags on a write of one.
        ("PWR", "SCR") | ("EXTI", "PR1" | "PR2") => return None,
        // RM0351 EXTI software requests remain set until PR clears them.
        ("EXTI", "SWIER1" | "SWIER2") => return None,
        _ => mask,
    })
}

fn check_registers(doc: &roxmltree::Document<'_>, block: &str, base: u32, layout: &[(&str, u32)]) {
    let peripheral = |name: &str| {
        doc.descendants()
            .find(|n| n.has_tag_name("peripheral") && field(*n, "name") == name)
            .unwrap()
    };
    let p = peripheral(block);
    assert_eq!(hex(p, "baseAddress"), base, "{block}");
    let source = p.attribute("derivedFrom").map_or(p, peripheral);
    let regs: Vec<_> = source
        .descendants()
        .filter(|n| n.has_tag_name("register") && (block != "FLASH" || field(*n, "name") == "ACR"))
        .collect();
    assert_eq!(regs.len(), layout.len(), "{block}");
    let mut reset_bus = Stm32l476Bus::new(true);
    if block != "RCC" {
        for (off, v) in [
            (AHB2ENR, 255 | 1 << 13),
            (APB1ENR1, 0x101e_0000),
            (APB1ENR2, 1),
            (APB2ENR, 0x4001),
        ] {
            reset_bus.write32(&(), RCC_BASE + off, v).unwrap();
        }
    }
    for &(name, off) in layout {
        let reg = *regs.iter().find(|r| field(**r, "name") == name).unwrap();
        assert_eq!(hex(reg, "addressOffset"), off, "{block}.{name}");
        let addr = base + off;
        assert_eq!(
            reset_bus.read32(&(), addr).unwrap(),
            expected_reset(block, name, hex(reg, "resetValue")),
            "{block}.{name} reset"
        );
        let Some(expected) = expected_mask(block, name, svd_mask(reg)) else {
            continue;
        };
        // RM0351 §9.2.8. Locks are set-only and SPF is W1C.
        if block == "SYSCFG" && off == 0x1c {
            assert_eq!(expected, 0x10f);
            let mut b = reset_bus.clone();
            b.write32(&(), addr, !0).unwrap();
            assert_eq!(b.read32(&(), addr), Ok(15));
            b.write32(&(), addr, 0).unwrap();
            assert_eq!(b.read32(&(), addr), Ok(15));
            continue;
        }
        let actual = if block.starts_with("ADC") {
            // Command bits, W1C flags and calibration trims depend on power state.
            mimop_stm32l476::adc::writable(if base == ADC_COMMON_BASE {
                0x300 + off
            } else {
                off
            })
        } else if let Some(id) = UsartId::ALL.into_iter().find(|id| id.base() == base) {
            // USART requests, data and enable bits can change the device state.
            reset_bus.usart(id).writable_mask(off)
        } else if block.starts_with("GPIO") && matches!(name, "BSRR" | "BRR" | "LCKR") {
            GpioPort::writable_mask(off)
        } else if block == "RCC" && matches!(off, CR | CSR | CICR | BDCR) {
            // All ones would request backup reset or an illegal range. CICR is write-only.
            mimop_stm32l476::rcc::writable(off)
        } else {
            let mut b = reset_bus.clone();
            b.write32(&(), addr, !0).unwrap();
            let ones = b.read32(&(), addr).unwrap();
            // RM0351 §6.4.28. Selecting absent EXTCLK inputs prevents switching back.
            if block == "RCC" && off == CCIPR {
                b = reset_bus.clone();
            }
            b.write32(&(), addr, 0).unwrap();
            ones ^ b.read32(&(), addr).unwrap()
        };
        assert_eq!(
            actual, expected,
            "{block}.{name} writable mask {actual:#x} vs {expected:#x}"
        );
    }
}

macro_rules! registers {
    ($($reg:ident),+ $(,)?) => { &[$((stringify!($reg),$reg)),+] };
}

fn document() -> roxmltree::Document<'static> {
    roxmltree::Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32l4/STM32L476.svd"
    ))
    .unwrap()
}

#[test]
fn rcc_registers_match_svd() {
    check_registers(
        &document(),
        "RCC",
        RCC_BASE,
        registers![
            CR,
            ICSCR,
            CFGR,
            PLLCFGR,
            PLLSAI1CFGR,
            PLLSAI2CFGR,
            CIER,
            CIFR,
            CICR,
            AHB1RSTR,
            AHB2RSTR,
            AHB3RSTR,
            APB1RSTR1,
            APB1RSTR2,
            APB2RSTR,
            AHB1ENR,
            AHB2ENR,
            AHB3ENR,
            APB1ENR1,
            APB1ENR2,
            APB2ENR,
            AHB1SMENR,
            AHB2SMENR,
            AHB3SMENR,
            APB1SMENR1,
            APB1SMENR2,
            APB2SMENR,
            CCIPR,
            BDCR,
            CSR
        ],
    );
}

#[test]
fn pwr_and_flash_registers_match_svd() {
    let doc = document();
    check_registers(
        &doc,
        "PWR",
        PWR_BASE,
        &[
            ("CR1", 0),
            ("CR2", 4),
            ("CR3", 8),
            ("CR4", 12),
            ("SR1", 16),
            ("SR2", 20),
            ("SCR", 24),
            ("PUCRA", 32),
            ("PDCRA", 36),
            ("PUCRB", 40),
            ("PDCRB", 44),
            ("PUCRC", 48),
            ("PDCRC", 52),
            ("PUCRD", 56),
            ("PDCRD", 60),
            ("PUCRE", 64),
            ("PDCRE", 68),
            ("PUCRF", 72),
            ("PDCRF", 76),
            ("PUCRG", 80),
            ("PDCRG", 84),
            ("PUCRH", 88),
            ("PDCRH", 92),
        ],
    );
    check_registers(&doc, "FLASH", FLASH_INTERFACE_BASE, &[("ACR", 0)]);
}

#[test]
fn gpio_registers_match_svd() {
    use mimop_stm32l476::gpio::reg::*;
    const ASCR: u32 = 0x2c;
    let doc = document();
    for p in PortId::ALL {
        check_registers(
            &doc,
            &format!("GPIO{}", p.letter()),
            p.base(),
            registers![
                MODER, OTYPER, OSPEEDR, PUPDR, IDR, ODR, BSRR, LCKR, AFRL, AFRH, BRR, ASCR
            ],
        );
    }
}

#[test]
fn exti_syscfg_and_dbg_registers_match_svd() {
    use mimop_stm32l476::exti::reg::*;
    let doc = document();
    check_registers(
        &doc,
        "EXTI",
        EXTI_BASE,
        registers![
            IMR1, EMR1, RTSR1, FTSR1, SWIER1, PR1, IMR2, EMR2, RTSR2, FTSR2, SWIER2, PR2
        ],
    );
    check_registers(
        &doc,
        "SYSCFG",
        SYSCFG_BASE,
        &[
            ("MEMRMP", MEMRMP),
            ("CFGR1", CFGR1),
            ("EXTICR1", EXTICR1),
            ("EXTICR2", 12),
            ("EXTICR3", 16),
            ("EXTICR4", EXTICR4),
            ("SCSR", 24),
            ("CFGR2", 28),
            ("SWPR", 32),
            ("SKR", 36),
        ],
    );
    check_registers(
        &doc,
        "DBGMCU",
        DBGMCU_BASE,
        &[
            ("IDCODE", 0),
            ("CR", 4),
            ("APB1_FZR1", 8),
            ("APB1_FZR2", 12),
            ("APB2_FZR", 16),
        ],
    );
}

#[test]
fn serial_registers_match_svd() {
    use mimop_stm32l476::usart::reg::*;
    let doc = document();
    for id in UsartId::ALL {
        let layout: &[(&str, u32)] = if id == UsartId::Lpuart1 {
            registers![CR1, CR2, CR3, BRR, RQR, ISR, ICR, RDR, TDR]
        } else {
            registers![CR1, CR2, CR3, BRR, GTPR, RTOR, RQR, ISR, ICR, RDR, TDR]
        };
        check_registers(&doc, id.name(), id.base(), layout);
    }
}

#[test]
fn apb2_timer_masks() {
    use mimop_stm32l476::tim::{TimId, reg::*};
    let doc = document();
    let bus = Stm32l476Bus::new(true);
    for base in [TIM1_BASE, TIM8_BASE, TIM15_BASE, TIM16_BASE, TIM17_BASE] {
        let id = TimId::ALL.into_iter().find(|id| id.base() == base).unwrap();
        let source = if base == TIM17_BASE { TIM16_BASE } else { base };
        let p = doc
            .descendants()
            .find(|n| n.has_tag_name("peripheral") && hex(*n, "baseAddress") == source)
            .unwrap();
        let mut masks = [0; 21];
        for r in p.descendants().filter(|n| n.has_tag_name("register")) {
            let off = hex(r, "addressOffset");
            if off <= OR {
                masks[off as usize / 4] |= svd_mask(r);
            }
        }
        // RM0351 §§30.4 and 32.6–7 include UIFREMAP and the advanced output fields.
        masks[CR1 as usize / 4] |= 1 << 11;
        // RM0351 specifies a full REP field and a second TIM15 channel missing in the SVD.
        if matches!(base, TIM1_BASE | TIM8_BASE) {
            masks[CR2 as usize / 4] |= 0xf5_0000;
            // RM0351 §30.4.5 includes SBIF at bit 13.
            masks[SR as usize / 4] |= 0x3_2000;
            masks[CCER as usize / 4] |= 0x33_0000;
            masks[RCR as usize / 4] = 0xffff;
            // RM0351 §§30.4.3, 32.6.3 place SMS[3] at bit 16.
            masks[SMCR as usize / 4] |= 1 << 16 | 8;
            masks[SR as usize / 4] |= 1 << 8;
            masks[EGR as usize / 4] |= 1 << 8;
            masks[BDTR as usize / 4] = 0x3ffffff;
        }
        if base == TIM15_BASE {
            masks[SMCR as usize / 4] = 0x100f7;
            for (off, bits) in [
                (CR2, 1 << 10),
                (DIER, 0x404),
                (SR, 0x404),
                (EGR, 4),
                (CCMR1, 0x100ff00),
                (CCER, 0xb0),
                (CCR2, 0xffff),
            ] {
                masks[off as usize / 4] |= bits;
            }
        }
        // RM0351 §§32.6.19 and 32.7.17.
        if matches!(base, TIM15_BASE | TIM16_BASE) {
            masks[OR as usize / 4] = 7;
        }
        for (i, mask) in masks.into_iter().enumerate() {
            assert_eq!(
                bus.tim(id).writable_mask(i as u32 * 4),
                mask,
                "{id:?} word {i}"
            );
        }
    }
}

#[test]
fn adc_registers_match_svd() {
    let doc = document();
    for (name, base) in [
        ("ADC1", ADC1_BASE),
        ("ADC2", ADC2_BASE),
        ("ADC3", ADC3_BASE),
    ] {
        check_registers(
            &doc,
            name,
            base,
            &[
                ("ISR", 0),
                ("IER", 4),
                ("CR", 8),
                ("CFGR", 12),
                ("CFGR2", 16),
                ("SMPR1", 20),
                ("SMPR2", 24),
                ("TR1", 32),
                ("TR2", 36),
                ("TR3", 40),
                ("SQR1", 48),
                ("SQR2", 52),
                ("SQR3", 56),
                ("SQR4", 60),
                ("DR", 64),
                ("JSQR", 76),
                ("OFR1", 96),
                ("OFR2", 100),
                ("OFR3", 104),
                ("OFR4", 108),
                ("JDR1", 128),
                ("JDR2", 132),
                ("JDR3", 136),
                ("JDR4", 140),
                ("AWD2CR", 160),
                ("AWD3CR", 164),
                ("DIFSEL", 176),
                ("CALFACT", 180),
            ],
        );
    }
    check_registers(
        &doc,
        "ADC_Common",
        ADC_COMMON_BASE,
        &[("CSR", 0), ("CCR", 8), ("CDR", 12)],
    );
}
