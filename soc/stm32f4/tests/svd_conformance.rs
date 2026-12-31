#[path = "support/spi_i2c_svd.rs"]
mod spi_i2c_svd;
use mimop::time::Tick;
use mimop_stm32f4::{
    adc::Adc,
    dbgmcu::Dbgmcu,
    dma::Dma,
    exti::Exti,
    f411::silicon_map,
    flash_interface::FlashInterface,
    gpio::{GpioPort, PortId},
    memory_map as map,
    pwr::Pwr,
    rcc::Rcc,
    rcc::bit as rcc_bit,
    syscfg::Syscfg,
    tim::{Tim, TimId},
    usart::Usart,
};

#[test]
fn silicon_slave_table_matches_svd() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32f4/STM32F411.svd"
    ))
    .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let peripherals = doc
        .descendants()
        .find(|n| n.has_tag_name("peripherals"))
        .unwrap();
    let mut expected: Vec<_> = peripherals
        .children()
        .filter(|n| n.has_tag_name("peripheral"))
        .map(|p| {
            let name = p
                .children()
                .find(|n| n.has_tag_name("name"))
                .unwrap()
                .text()
                .unwrap();
            let address = p
                .children()
                .find(|n| n.has_tag_name("baseAddress"))
                .unwrap()
                .text()
                .unwrap();
            (
                u32::from_str_radix(
                    address.trim_start_matches("0x").trim_start_matches("0X"),
                    16,
                )
                .unwrap(),
                name,
            )
        })
        .collect();
    use mimop_stm32f4::{chip::F4Chip, f411::Stm32f411, i2c::I2cId};
    spi_i2c_svd::check(
        &doc,
        &mut expected,
        &Stm32f411::SPI
            .iter()
            .map(|id| (id.base(), id.irq()))
            .collect::<Vec<_>>(),
        &I2cId::ALL.map(|id| (id.base(), id.ev_irq(), id.er_irq())),
    );
    expected.sort();
    assert_eq!(silicon_map::PERIPHERAL_BASES, expected);
}

#[test]
fn silicon_slave_ranges_follow_rm0383_table_1() {
    assert!(!silicon_map::unmodelled_slave(0x5000_1000));
    assert!(silicon_map::unmodelled_slave(0x5003_ffff));
    assert!(!silicon_map::unmodelled_slave(0x5004_0000));
    assert!(!silicon_map::unmodelled_slave(0x4002_67ff));
    assert!(!silicon_map::unmodelled_slave(0x4002_6800));
    let base = 0x4001_2000;
    assert!(!silicon_map::unmodelled_slave(base + 0x3ff));
    assert!(!silicon_map::unmodelled_slave(base + 0x400));
    assert!(!silicon_map::unmodelled_slave(0x4002_33ff));
    for base in [0x4002_3800, 0x4002_3c00] {
        assert!(silicon_map::unmodelled_slave(base + 0x3ff));
    }
}

#[test]
fn dma_register_contract_matches_svd() {
    // RM0383 §9.5: DMA1 derives from DMA2 in the ST SVD. ACK at bit 20 is
    // listed on S1/S2 only; RM0383 reserves it, so the model reads it as zero.
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32f4/STM32F411.svd"
    ))
    .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let dma2 = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral") && child(*n, "name").and_then(|x| x.text()) == Some("DMA2")
        })
        .unwrap();
    let dma1 = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral") && child(*n, "name").and_then(|x| x.text()) == Some("DMA1")
        })
        .unwrap();
    assert_eq!(dma1.attribute("derivedFrom"), Some("DMA2"));
    assert_eq!(value(dma1, "baseAddress"), Some(map::DMA1_BASE));
    assert_eq!(value(dma2, "baseAddress"), Some(map::DMA2_BASE));
    for register in child(dma2, "registers")
        .unwrap()
        .children()
        .filter(|n| n.has_tag_name("register"))
    {
        let offset = value(register, "addressOffset").unwrap();
        let name = child(register, "name").unwrap().text().unwrap();
        assert_eq!(
            Dma::new().read(offset),
            value(register, "resetValue").unwrap_or(0),
            "{name} reset"
        );
        let mut fields = 0u32;
        for field in child(register, "fields")
            .unwrap()
            .children()
            .filter(|n| n.has_tag_name("field"))
        {
            if child(field, "access").and_then(|n| n.text()) == Some("read-only") {
                continue;
            }
            let bit = value(field, "bitOffset").unwrap();
            let width = value(field, "bitWidth").unwrap();
            fields |= (((1u64 << width) - 1) as u32) << bit;
        }
        if child(register, "access").and_then(|n| n.text()) == Some("read-only") {
            fields = 0;
        }
        if name.starts_with('S') && name.ends_with("CR") {
            fields &= !(1 << 20);
        }
        assert_eq!(Dma::writable_mask(offset), fields, "{name} writable mask");
    }
}

// The ST SVD values below conflict with RM0383 §6.3, §3.8, §8.4, §19.6, §23.6.
const RESET_DEVIATIONS: &[(&str, &str, u32, u32, &str)] = &[
    ("RCC", "AHB1ENR", 0x0010_0000, 0, "RM0383 §6.3"),
    (
        "RCC",
        "AHB1LPENR",
        0x7e67_91ff,
        0x0061_900f,
        "RM0383 §6.3.13",
    ),
    ("RCC", "AHB2LPENR", 0xf1, 0x80, "RM0383 §6.3.14"),
    (
        "RCC",
        "APB1LPENR",
        0x36fe_c9ff,
        0x10e2_c80f,
        "RM0383 §6.3.15",
    ),
    (
        "RCC",
        "APB2LPENR",
        0x0007_5f33,
        0x0007_7930,
        "RM0383 §6.3.16",
    ),
    (
        "RCC",
        "PLLI2SCFGR",
        0x2000_3000,
        0x2400_3000,
        "RM0383 §6.3.20 reserved bit 26 resets set",
    ),
    ("FLASH", "OPTCR", 0x14, 0x0fff_aaed, "RM0383 §3.8"),
    ("PWR", "CR", 0, 0x8000, "RM0383 §5.4.1 VOS reset scale 2"),
    ("GPIOA", "OSPEEDR", 0, 0x0c00_0000, "RM0383 §8.4"),
    (
        "USART1",
        "SR",
        0x00c0_0000,
        0xc0,
        "RM0383 §19.6.1: SVD and RM both print 0x00C0_0000; bit-position typo, TXE[7]/TC[6] imply 0xC0",
    ),
    (
        "USART2",
        "SR",
        0x00c0_0000,
        0xc0,
        "RM0383 §19.6.1: SVD and RM both print 0x00C0_0000; bit-position typo, TXE[7]/TC[6] imply 0xC0",
    ),
    (
        "USART6",
        "SR",
        0x00c0_0000,
        0xc0,
        "RM0383 §19.6.1: SVD and RM both print 0x00C0_0000; bit-position typo, TXE[7]/TC[6] imply 0xC0",
    ),
    (
        "DBG",
        "DBGMCU_IDCODE",
        0x1000_6411,
        0x1000_6431,
        "RM0383 §23.6",
    ),
];
const FIELD_DEVIATIONS: &[(&str, &str, u32, &str)] = &[
    (
        "PWR",
        "CR",
        (1 << 10) | (1 << 11) | (1 << 20) | (1 << 21),
        "RM0383 §5.4.1 LPLVDS, MRLVDS, FMSSR, FISSR",
    ),
    ("SYSCFG", "CMPCR", 1, "RM0383 §7.2.7 CMP_PD is writable"),
    (
        "RCC",
        "APB2ENR",
        rcc_bit::APB2ENR_SPI5EN,
        "RM0383 §6.3.12 SPI5EN",
    ),
    (
        "RCC",
        "APB2RSTR",
        rcc_bit::APB2RSTR_SPI4RST,
        "RM0383 §6.3.10 SPI4RST",
    ),
    (
        "RCC",
        "APB2RSTR",
        rcc_bit::APB2RSTR_SPI5RST,
        "RM0383 §6.3.10 SPI5RST",
    ),
    (
        "RCC",
        "APB2LPENR",
        rcc_bit::APB2LPENR_SPI5LPEN,
        "RM0383 §6.3.16 SPI5LPEN",
    ),
    ("FLASH", "ACR", 1 << 3, "RM0383 §3.8 LATENCY[3]"),
    ("FLASH", "SR", 1 << 8, "RM0383 §3.8 RDERR"),
    (
        "RCC",
        "PLLI2SCFGR",
        0x3f,
        "RM0383 §6.3.20 PLLI2SM[5:0] omitted by SVD",
    ),
    (
        "RCC",
        "BDCR",
        1 << 3,
        "RM0383 §6.3.17 LSEMOD omitted by SVD",
    ),
    (
        "FLASH",
        "OPTCR",
        1 << 31,
        "RM0383 §3.8.6 SPRMOD omitted by SVD",
    ),
];
const SVD_ONLY_FIELDS: &[(&str, &str, u32, &str)] = &[
    ("PWR", "CSR", 1 << 14, "RM0383 §5.4.2 VOSRDY is read-only"),
    ("TIM3", "CNT", 0xffff_0000, "RM0383 §13.4 16-bit counter"),
    (
        "TIM3",
        "ARR",
        0xffff_0000,
        "RM0383 §13.4 16-bit auto-reload",
    ),
    ("TIM3", "CCR1", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    ("TIM3", "CCR2", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    ("TIM3", "CCR3", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    ("TIM3", "CCR4", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    ("TIM4", "CNT", 0xffff_0000, "RM0383 §13.4 16-bit counter"),
    (
        "TIM4",
        "ARR",
        0xffff_0000,
        "RM0383 §13.4 16-bit auto-reload",
    ),
    ("TIM4", "CCR1", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    ("TIM4", "CCR2", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    ("TIM4", "CCR3", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    ("TIM4", "CCR4", 0xffff_0000, "RM0383 §13.4 16-bit compare"),
    (
        "FLASH",
        "OPTCR",
        0x0f00_0000,
        "RM0383 §3.8.6 bits 27:24 reserved despite SVD nWRP width",
    ),
    (
        "RCC",
        "CSR",
        0xfe00_0000,
        "RM0383 §6.3.18 reset flags cleared via RMVF",
    ),
];
const MISSING_SVD_REGISTERS: &[(&str, &str, u32, &str)] =
    &[("RCC", "DCKCFGR", 0x8c, "RM0383 §6.3")];

fn number(s: &str) -> u32 {
    let s = s.trim();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(h, 16).unwrap()
    } else {
        s.parse().unwrap()
    }
}
fn child<'a>(n: roxmltree::Node<'a, 'a>, name: &str) -> Option<roxmltree::Node<'a, 'a>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}
fn value(n: roxmltree::Node<'_, '_>, name: &str) -> Option<u32> {
    child(n, name).and_then(|n| n.text()).map(number)
}

#[test]
fn offsets_resets_and_writable_field_masks() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32f4/STM32F411.svd"
    );
    let xml = match std::fs::read_to_string(path) {
        Ok(x) => x,
        Err(e) => {
            if std::env::var("MIMOP_REQUIRE_FIRMWARE").as_deref() == Ok("1") {
                panic!("SVD required: {e}")
            }
            eprintln!(
                "skipping SVD test: {e}; run `git submodule update --init third_party/cmsis-svd-stm32`"
            );
            return;
        }
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let peripherals = doc
        .descendants()
        .filter(|n| n.has_tag_name("peripheral"))
        .collect::<Vec<_>>();
    for name in [
        "RCC",
        "FLASH",
        "GPIOA",
        "GPIOB",
        "GPIOC",
        "GPIOD",
        "GPIOE",
        "GPIOH",
        "USART1",
        "USART2",
        "USART6",
        "DBG",
        "SYSCFG",
        "EXTI",
        "ADC1",
        "ADC_Common",
    ] {
        let p = peripherals
            .iter()
            .copied()
            .find(|p| child(*p, "name").and_then(|n| n.text()) == Some(name))
            .unwrap();
        let source = if let Some(base) = p.attribute("derivedFrom") {
            peripherals
                .iter()
                .copied()
                .find(|q| child(*q, "name").and_then(|n| n.text()) == Some(base))
                .unwrap()
        } else {
            p
        };
        let base = match name {
            "RCC" => map::RCC_BASE,
            "FLASH" => map::FLASH_INTERFACE_BASE,
            "GPIOA" => map::GPIOA_BASE,
            "GPIOB" => map::GPIOB_BASE,
            "GPIOC" => map::GPIOC_BASE,
            "GPIOD" => map::GPIOD_BASE,
            "GPIOE" => map::GPIOE_BASE,
            "GPIOH" => map::GPIOH_BASE,
            "USART1" => map::USART1_BASE,
            "USART2" => map::USART2_BASE,
            "USART6" => map::USART6_BASE,
            "DBG" => map::DBGMCU_BASE,
            "SYSCFG" => map::SYSCFG_BASE,
            "EXTI" => map::EXTI_BASE,
            "ADC1" => map::ADC1_BASE,
            "ADC_Common" => map::ADC_COMMON_BASE,
            _ => unreachable!(),
        };
        assert_eq!(value(p, "baseAddress"), Some(base), "{name} baseAddress");
        let regs = child(source, "registers").unwrap();
        let expected_offsets: &[u32] = match name {
            "RCC" => &[
                0, 4, 8, 12, 0x10, 0x14, 0x20, 0x24, 0x30, 0x34, 0x40, 0x44, 0x50, 0x54, 0x60,
                0x64, 0x70, 0x74, 0x80, 0x84, 0x8c,
            ],
            "FLASH" => &[0, 4, 8, 12, 16, 20],
            "DBG" => &[0, 4, 8, 12],
            "SYSCFG" => &[0, 4, 8, 12, 16, 20, 32],
            "EXTI" => &[0, 4, 8, 12, 16, 20],
            "ADC1" => &[
                0, 4, 8, 12, 16, 20, 24, 28, 32, 36, 40, 44, 48, 52, 56, 60, 64, 68, 72, 76,
            ],
            "ADC_Common" => &[0, 4],
            n if n.starts_with("GPIO") => &[0, 4, 8, 12, 16, 20, 24, 28, 32, 36],
            _ => &[0, 4, 8, 12, 16, 20, 24],
        };
        for &offset in expected_offsets {
            let listed = regs
                .children()
                .filter(|n| n.has_tag_name("register"))
                .any(|n| value(n, "addressOffset") == Some(offset));
            let missing = MISSING_SVD_REGISTERS
                .iter()
                .find(|(p, _, o, _)| *p == name && *o == offset);
            assert_eq!(
                listed,
                missing.is_none(),
                "{name} register offset {offset:#x}"
            );
        }
        for reg in regs.children().filter(|n| n.has_tag_name("register")) {
            let rn = child(reg, "name").unwrap().text().unwrap();
            let o = value(reg, "addressOffset").unwrap();
            let modeled = match name {
                "RCC" => Rcc::new(Some(8_000_000)).read(o),
                "FLASH" => FlashInterface::new().read(o),
                "GPIOA" => GpioPort::new(PortId::A).read(o),
                "GPIOB" => GpioPort::new(PortId::B).read(o),
                "GPIOC" => GpioPort::new(PortId::C).read(o),
                "GPIOD" => GpioPort::new(PortId::D).read(o),
                "GPIOE" => GpioPort::new(PortId::E).read(o),
                "GPIOH" => GpioPort::new(PortId::H).read(o),
                "DBG" => Dbgmcu::new().read(o),
                "SYSCFG" => Syscfg::new().read(o),
                "EXTI" => Exti::new().read(o),
                "ADC1" => Adc::new().peek(o),
                "ADC_Common" => Adc::new().peek(o + 0x300),
                _ => Usart::new().read(o, Tick(0)),
            };
            if rn == "IDR" {
                continue;
            }
            let svd_reset = value(reg, "resetValue").unwrap_or(0);
            let deviation = RESET_DEVIATIONS
                .iter()
                .find(|(p, r, _, _, _)| *p == name && *r == rn);
            let expected = if let Some((_, _, svd, model, section)) = deviation {
                assert_eq!(svd_reset, *svd, "stale deviation {name}.{rn} ({section})");
                *model
            } else {
                svd_reset
            };
            assert_eq!(modeled, expected, "{name}.{rn} @ {o:#x}");
            let fields = child(reg, "fields")
                .map(|f| {
                    f.children()
                        .filter(|n| n.has_tag_name("field"))
                        .filter(|f| {
                            child(*f, "access")
                                .or_else(|| child(reg, "access"))
                                .and_then(|a| a.text())
                                != Some("read-only")
                        })
                        .fold(0u32, |acc, f| {
                            let b = value(f, "bitOffset").unwrap_or(0);
                            let w = value(f, "bitWidth").unwrap_or(1);
                            acc | (((1u64 << w) - 1) as u32) << b
                        })
                })
                .unwrap_or(0);
            let writable = match name {
                "RCC" => Rcc::writable_mask(o),
                "FLASH" => FlashInterface::writable_mask(o),
                "GPIOA" | "GPIOB" | "GPIOC" | "GPIOD" | "GPIOE" | "GPIOH" => {
                    GpioPort::writable_mask(o)
                }
                "DBG" => Dbgmcu::writable_mask(o),
                "SYSCFG" => Syscfg::writable_mask(o),
                "EXTI" => Exti::writable_mask(o),
                "ADC1" => Adc::writable_mask(o),
                "ADC_Common" => Adc::writable_mask(o + 0x300),
                _ => Usart::writable_mask(o),
            };
            let allowed_extra = FIELD_DEVIATIONS
                .iter()
                .filter(|(peripheral, register, _, _)| *peripheral == name && *register == rn)
                .fold(0, |mask, (_, _, field, _)| mask | field);
            let allowed_missing = SVD_ONLY_FIELDS
                .iter()
                .filter(|(peripheral, register, _, _)| *peripheral == name && *register == rn)
                .fold(0, |mask, (_, _, field, _)| mask | field);
            assert_eq!(
                writable & !(fields | allowed_extra),
                0,
                "{name}.{rn} model-only bits"
            );
            assert_eq!(
                fields & !(writable | allowed_missing),
                0,
                "{name}.{rn} SVD-only bits"
            );
        }
    }
}

#[test]
fn nvic_implemented_positions_match_svd_interrupts() {
    use mimop_stm32f4::f411::nvic::{IMPLEMENTED, IRQ_COUNT};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32f4/STM32F411.svd"
    );
    let xml = std::fs::read_to_string(path).expect("STM32F411 SVD required for NVIC numbering");
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut actual = [0u32; 3];
    for interrupt in doc
        .descendants()
        .filter(|node| node.has_tag_name("interrupt"))
    {
        let irq: usize = interrupt
            .children()
            .find(|node| node.has_tag_name("value"))
            .unwrap()
            .text()
            .unwrap()
            .parse()
            .unwrap();
        assert!(irq < IRQ_COUNT);
        actual[irq / 32] |= 1 << (irq % 32);
    }
    // RM0383 Table 37 includes FPU_IRQn=81; STM32F411.svd omits it.
    actual[81 / 32] |= 1 << (81 % 32);
    assert_eq!(IMPLEMENTED, actual);
}

#[test]
fn pwr_and_timer_register_contract_matches_svd() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32f4/STM32F411.svd"
    ))
    .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let instances = [
        ("TIM1", TimId::One),
        ("TIM2", TimId::Two),
        ("TIM3", TimId::Three),
        ("TIM4", TimId::Four),
        ("TIM5", TimId::Five),
        ("TIM9", TimId::Nine),
        ("TIM10", TimId::Ten),
        ("TIM11", TimId::Eleven),
    ];
    for (name, id) in [("PWR", None)]
        .into_iter()
        .chain(instances.map(|(n, id)| (n, Some(id))))
    {
        let peripheral = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("peripheral")
                    && child(*n, "name").and_then(|x| x.text()) == Some(name)
            })
            .unwrap();
        assert_eq!(
            value(peripheral, "baseAddress"),
            Some(id.map_or(0x4000_7000, TimId::base))
        );
        let source = peripheral
            .attribute("derivedFrom")
            .map_or(peripheral, |parent| {
                doc.descendants()
                    .find(|n| {
                        n.has_tag_name("peripheral")
                            && child(*n, "name").and_then(|x| x.text()) == Some(parent)
                    })
                    .unwrap()
            });
        for register in child(source, "registers")
            .unwrap()
            .children()
            .filter(|n| n.has_tag_name("register"))
        {
            let offset = value(register, "addressOffset").unwrap();
            let label = child(register, "name").unwrap().text().unwrap();
            if label.ends_with("_Input") {
                continue;
            }
            let reset = value(register, "resetValue").unwrap_or(0);
            let model = if let Some(id) = id {
                Tim::new(id).peek(offset)
            } else {
                Pwr::new().read(offset, false)
            };
            let deviation = RESET_DEVIATIONS
                .iter()
                .find(|(p, r, _, _, _)| *p == name && *r == label);
            let expected = if label == "ARR" {
                if matches!(name, "TIM2" | "TIM5") {
                    u32::MAX
                } else {
                    0xffff
                }
            } else if let Some((_, _, svd, modeled, section)) = deviation {
                assert_eq!(reset, *svd, "stale deviation {name}.{label} ({section})");
                *modeled
            } else {
                reset
            };
            assert_eq!(model, expected, "{name}.{label} reset");
            let fields = child(register, "fields")
                .unwrap()
                .children()
                .filter(|n| n.has_tag_name("field"))
                .filter(|f| child(*f, "access").and_then(|n| n.text()) != Some("read-only"))
                .fold(0u32, |mask, f| {
                    let b = value(f, "bitOffset").unwrap();
                    let w = value(f, "bitWidth").unwrap();
                    mask | (((1u64 << w) - 1) as u32) << b
                });
            let writable = if let Some(id) = id {
                Tim::new(id).writable_mask(offset)
            } else {
                Pwr::writable_mask(offset)
            };
            let extra = FIELD_DEVIATIONS
                .iter()
                .filter(|(p, r, _, _)| *p == name && *r == label)
                .fold(0, |m, (_, _, bits, _)| m | bits);
            let absent = SVD_ONLY_FIELDS
                .iter()
                .filter(|(p, r, _, _)| *p == name && *r == label)
                .fold(0, |m, (_, _, bits, _)| m | bits);
            assert_eq!(
                writable & !(fields | extra),
                0,
                "{name}.{label} model-only bits"
            );
            assert_eq!(
                fields & !(writable | absent),
                0,
                "{name}.{label} SVD-only bits"
            );
        }
    }
}
