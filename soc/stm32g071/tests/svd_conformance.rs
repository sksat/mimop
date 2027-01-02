use mimop::bus::BusAccessor;
use mimop_stm32g071::bus::Stm32g071Bus;
use roxmltree::Document;

#[test]
fn modelled_bases_match_pinned_svd() {
    let xml = include_str!("../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd");
    let doc = Document::parse(xml).unwrap();
    for (name, base) in mimop_stm32g071::memory_map::MODELLED
        .iter()
        .chain(mimop_stm32g071::memory_map::UNIMPLEMENTED)
    {
        let node = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("peripheral")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(*name))
            })
            .unwrap();
        let actual = node
            .children()
            .find(|c| c.has_tag_name("baseAddress"))
            .unwrap()
            .text()
            .unwrap();
        assert_eq!(
            u32::from_str_radix(actual.trim_start_matches("0x"), 16).unwrap(),
            *base,
            "{name}"
        );
    }
    for peripheral in doc.descendants().filter(|n| n.has_tag_name("peripheral")) {
        let Some(name) = peripheral
            .children()
            .find(|n| n.has_tag_name("name"))
            .and_then(|n| n.text())
        else {
            continue;
        };
        let all = mimop_stm32g071::memory_map::MODELLED
            .iter()
            .chain(mimop_stm32g071::memory_map::UNIMPLEMENTED);
        if name == "DMA2" {
            // The pinned G071 SVD includes a DMA2 block absent from this die.
            assert_eq!(
                peripheral
                    .children()
                    .find(|n| n.has_tag_name("baseAddress"))
                    .and_then(|n| n.text()),
                Some("0x40020400")
            );
            continue;
        }
        assert!(
            all.into_iter().any(|(n, _)| *n == name),
            "missing SVD peripheral {name}"
        );
    }
}

#[test]
fn selected_register_offsets_and_resets_match_svd() {
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1034, 0x2f).unwrap();
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_103c, (1 << 17) | (1 << 20) | (1 << 28))
        .unwrap();
    b.write32(&(), 0x4002_1040, (1 << 14) | (1 << 20) | 1)
        .unwrap();
    let cases = [
        ("RCC", "ICSCR", 0x4002_1004),
        ("RCC", "PLLSYSCFGR", 0x4002_100c),
        ("FLASH", "ACR", 0x4002_2000),
        ("FLASH", "CR", 0x4002_2014),
        ("PWR", "CR1", 0x4000_7000),
        ("SYSCFG", "CFGR1", 0x4001_0000),
        ("GPIOA", "MODER", 0x5000_0000),
        ("GPIOA", "OSPEEDR", 0x5000_0008),
        ("GPIOA", "PUPDR", 0x5000_000c),
        ("GPIOB", "MODER", 0x5000_0400),
        ("DMA1", "DMA_CCR1", 0x4002_0008),
        ("DMAMUX", "DMAMUX_C0CR", 0x4002_0800),
        ("USART1", "ISR", 0x4001_381c),
        ("LPUART", "ISR", 0x4000_801c),
        ("ADC", "ADC_ISR", 0x4001_2400),
        ("ADC", "ADC_AWD1TR", 0x4001_2420),
        ("ADC", "ADC_CCR", 0x4001_2708),
    ];
    for (peripheral, register, address) in cases {
        let p = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("peripheral")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(peripheral))
            })
            .unwrap();
        let base = p
            .children()
            .find(|n| n.has_tag_name("baseAddress"))
            .unwrap()
            .text()
            .unwrap();
        let r = p
            .descendants()
            .find(|n| {
                n.has_tag_name("register")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(register))
            })
            .unwrap();
        let offset = r
            .children()
            .find(|n| n.has_tag_name("addressOffset"))
            .unwrap()
            .text()
            .unwrap();
        let reset = r
            .children()
            .find(|n| n.has_tag_name("resetValue"))
            .unwrap()
            .text()
            .unwrap();
        let parse = |s: &str| {
            u32::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).unwrap()
        };
        assert_eq!(
            address,
            parse(base) + parse(offset),
            "{peripheral}.{register}"
        );
        assert_eq!(
            b.read32(&(), address).unwrap(),
            if peripheral == "RCC" && register == "ICSCR" {
                0x4040 // RM0444 §5.4 overrides the pinned SVD reset value.
            } else {
                parse(reset)
            },
            "{peripheral}.{register}"
        );
    }
}

#[test]
fn irq_numbers_match_svd() {
    use mimop_stm32g071::memory_map as m;
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let cases = [
        ("FLASH", m::IRQ_FLASH),
        ("RCC", m::IRQ_RCC),
        ("EXTI0_1", m::IRQ_EXTI0_1),
        ("EXTI2_3", m::IRQ_EXTI2_3),
        ("EXTI4_15", m::IRQ_EXTI4_15),
        ("DMA1_Channel1", m::IRQ_DMA1_CH1),
        ("DMA1_Channel2_3", m::IRQ_DMA1_CH2_3),
        (
            "DMA1_Channel4_5_6_7_DMAMUX_DMA2_Channel1_2_3_4_5",
            m::IRQ_DMA1_CH4_7,
        ),
        ("USART1", m::IRQ_USART1),
        ("USART2", m::IRQ_USART2),
        ("USART3_USART4_LPUART1", m::IRQ_USART3_4_LPUART1),
    ];
    for (name, expected) in cases {
        let irq = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("interrupt")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(name))
            })
            .unwrap();
        let value = irq
            .children()
            .find(|n| n.has_tag_name("value"))
            .unwrap()
            .text()
            .unwrap()
            .parse::<u8>()
            .unwrap();
        assert_eq!(value, expected, "{name}");
    }
}

#[test]
fn every_known_unimplemented_base_halts_with_its_name() {
    for &(name, base) in mimop_stm32g071::memory_map::UNIMPLEMENTED {
        let mut b = Stm32g071Bus::new(None);
        b.read32(&(), base).unwrap();
        assert_eq!(
            b.halt_reason(),
            Some(format!("unimplemented STM32G071 peripheral {name}").as_str()),
            "{name}"
        );
    }
}

#[test]
fn gpio_register_masks_offsets_and_resets_match_svd() {
    use mimop_stm32g071::gpio::{GpioPort, PortId};
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    for (name, id) in [
        ("GPIOA", PortId::A),
        ("GPIOB", PortId::B),
        ("GPIOC", PortId::C),
        ("GPIOD", PortId::D),
        ("GPIOF", PortId::F),
    ] {
        let gpio = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("peripheral")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(name))
            })
            .unwrap();
        let source = if let Some(derived) = gpio.attribute("derivedFrom") {
            doc.descendants()
                .find(|n| {
                    n.has_tag_name("peripheral")
                        && n.children()
                            .any(|c| c.has_tag_name("name") && c.text() == Some(derived))
                })
                .unwrap()
        } else {
            gpio
        };
        let mut port = GpioPort::new(id);
        for reg in source.descendants().filter(|n| n.has_tag_name("register")) {
            let name = reg
                .children()
                .find(|n| n.has_tag_name("name"))
                .unwrap()
                .text()
                .unwrap();
            let parse = |tag: &str| {
                u32::from_str_radix(
                    reg.children()
                        .find(|n| n.has_tag_name(tag))
                        .unwrap()
                        .text()
                        .unwrap()
                        .trim_start_matches("0x"),
                    16,
                )
                .unwrap()
            };
            let offset = parse("addressOffset");
            let reset = parse("resetValue");
            let access = reg
                .children()
                .find(|n| n.has_tag_name("access"))
                .unwrap()
                .text()
                .unwrap();
            let mut writable = 0;
            if access != "read-only" {
                for field in reg.descendants().filter(|n| n.has_tag_name("field")) {
                    let bit = |tag: &str| {
                        field
                            .children()
                            .find(|n| n.has_tag_name(tag))
                            .unwrap()
                            .text()
                            .unwrap()
                            .parse::<u32>()
                            .unwrap()
                    };
                    writable |= (((1u64 << bit("bitWidth")) - 1) << bit("bitOffset")) as u32;
                }
            }
            assert_eq!(GpioPort::writable_mask(offset), writable, "{name} mask");
            if name != "IDR" {
                assert_eq!(port.read(offset), reset, "{name} reset");
            }
        }
    }
}

#[test]
fn exti_register_offsets_resets_and_masks_match_svd() {
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let exti = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral")
                && n.children()
                    .any(|c| c.has_tag_name("name") && c.text() == Some("EXTI"))
        })
        .unwrap();
    let expected = [
        ("RTSR1", 0, 0, 0x7ffff),
        ("FTSR1", 4, 0, 0x7ffff),
        ("SWIER1", 8, 0, 0x7ffff),
        ("RPR1", 12, 0, 0x7ffff),
        ("FPR1", 16, 0, 0x7ffff),
        ("EXTICR1", 0x60, 0, u32::MAX),
        ("EXTICR2", 0x64, 0, u32::MAX),
        ("EXTICR3", 0x68, 0, u32::MAX),
        ("EXTICR4", 0x6c, 0, u32::MAX),
        ("IMR1", 0x80, 0xfff8_0000, u32::MAX),
        ("EMR1", 0x84, 0, 0xfeaf_ffff),
    ];
    let b = Stm32g071Bus::new(None);
    for (name, offset, reset, mask) in expected {
        let reg = exti
            .descendants()
            .find(|n| {
                n.has_tag_name("register")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(name))
            })
            .unwrap();
        let hex = |tag: &str| {
            u32::from_str_radix(
                reg.children()
                    .find(|n| n.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
                    .trim_start_matches("0x"),
                16,
            )
            .unwrap()
        };
        assert_eq!(hex("addressOffset"), offset, "{name} offset");
        assert_eq!(hex("resetValue"), reset, "{name} reset");
        let mut svd_mask = 0;
        for field in reg.descendants().filter(|n| n.has_tag_name("field")) {
            let value = |tag| {
                field
                    .children()
                    .find(|n| n.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
                    .parse::<u32>()
                    .unwrap()
            };
            svd_mask |= (((1u64 << value("bitWidth")) - 1) << value("bitOffset")) as u32;
        }
        assert_eq!(svd_mask, mask, "{name} mask");
        assert_eq!(
            b.peek(0x4002_1800 + offset, 4),
            Some(reset),
            "{name} bus reset"
        );
    }
}

#[test]
fn rcc_all_register_offsets_resets_and_masks_match_svd() {
    use mimop_stm32g071::rcc::Rcc;
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let rcc = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral")
                && n.children()
                    .any(|c| c.has_tag_name("name") && c.text() == Some("RCC"))
        })
        .unwrap();
    let model = Rcc::new(None);
    for reg in rcc.descendants().filter(|n| n.has_tag_name("register")) {
        let child = |tag| {
            reg.children()
                .find(|n| n.has_tag_name(tag))
                .unwrap()
                .text()
                .unwrap()
        };
        let parse = |tag| {
            u32::from_str_radix(
                child(tag).trim_start_matches("0x").trim_start_matches("0X"),
                16,
            )
            .unwrap()
        };
        let name = child("name");
        let offset = parse("addressOffset");
        let mut mask = 0;
        for field in reg.descendants().filter(|n| n.has_tag_name("field")) {
            let access = field
                .children()
                .find(|n| n.has_tag_name("access"))
                .and_then(|n| n.text())
                .or_else(|| {
                    reg.children()
                        .find(|n| n.has_tag_name("access"))
                        .and_then(|n| n.text())
                })
                .unwrap_or("read-write");
            if access == "read-only" {
                continue;
            }
            let bit = |tag| {
                field
                    .children()
                    .find(|n| n.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
                    .parse::<u32>()
                    .unwrap()
            };
            mask |= (((1u64 << bit("bitWidth")) - 1) << bit("bitOffset")) as u32;
        }
        if name == "CFGR" {
            // RM0444 §5.4.3. MCOPRE is writable.
            mask |= 7 << 28;
        }
        assert_eq!(Rcc::writable_mask(offset), mask, "{name} mask");
        // RM0444 §5.4 overrides these stale zero/reserved-bit SVD reset values.
        let expected = match name {
            "CR" => 0x500,
            "ICSCR" => 0x4040,
            "AHBENR" => 0x100,
            "AHBSMENR" => 0x0005_1301,
            "APBSMENR1" => 0xff7e_4c33,
            "APBSMENR2" => 0x0017_d801,
            "CSR" => (1 << 26) | (1 << 27),
            _ => parse("resetValue"),
        };
        assert_eq!(model.read(offset), expected, "{name} reset");
    }
}

#[test]
fn pwr_all_register_offsets_resets_and_masks_match_svd() {
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let pwr = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral")
                && n.children()
                    .any(|c| c.has_tag_name("name") && c.text() == Some("PWR"))
        })
        .unwrap();
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_103c, 1 << 28).unwrap();
    for reg in pwr.descendants().filter(|n| n.has_tag_name("register")) {
        let child = |tag| {
            reg.children()
                .find(|n| n.has_tag_name(tag))
                .unwrap()
                .text()
                .unwrap()
        };
        let parse = |tag| {
            u32::from_str_radix(
                child(tag).trim_start_matches("0x").trim_start_matches("0X"),
                16,
            )
            .unwrap()
        };
        let name = child("name");
        let offset = parse("addressOffset");
        let mut mask = 0;
        let register_access = reg
            .children()
            .find(|n| n.has_tag_name("access"))
            .and_then(|n| n.text())
            .unwrap_or("read-write");
        for field in reg.descendants().filter(|n| n.has_tag_name("field")) {
            let access = field
                .children()
                .find(|n| n.has_tag_name("access"))
                .and_then(|n| n.text())
                .unwrap_or(register_access);
            if access == "read-only" {
                continue;
            }
            let bit = |tag| {
                field
                    .children()
                    .find(|n| n.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
                    .parse::<u32>()
                    .unwrap()
            };
            mask |= (((1u64 << bit("bitWidth")) - 1) << bit("bitOffset")) as u32;
        }
        assert_eq!(Stm32g071Bus::pwr_writable_mask(offset), mask, "{name} mask");
        assert_eq!(
            b.peek(0x4000_7000 + offset, 4),
            Some(parse("resetValue")),
            "{name} reset"
        );
    }
}

#[test]
fn flash_all_register_offsets_resets_and_masks_match_svd() {
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let flash = doc
        .descendants()
        .find(|n| {
            n.has_tag_name("peripheral")
                && n.children()
                    .any(|c| c.has_tag_name("name") && c.text() == Some("FLASH"))
        })
        .unwrap();
    let b = Stm32g071Bus::new(None);
    for reg in flash.descendants().filter(|n| n.has_tag_name("register")) {
        let child = |tag| {
            reg.children()
                .find(|n| n.has_tag_name(tag))
                .unwrap()
                .text()
                .unwrap()
        };
        let parse = |tag| {
            u32::from_str_radix(
                child(tag).trim_start_matches("0x").trim_start_matches("0X"),
                16,
            )
            .unwrap()
        };
        let name = child("name");
        let offset = parse("addressOffset");
        let register_access = reg
            .children()
            .find(|n| n.has_tag_name("access"))
            .and_then(|n| n.text())
            .unwrap_or("read-write");
        let mut mask = 0;
        for field in reg.descendants().filter(|n| n.has_tag_name("field")) {
            let access = field
                .children()
                .find(|n| n.has_tag_name("access"))
                .and_then(|n| n.text())
                .unwrap_or(register_access);
            if access == "read-only" {
                continue;
            }
            let bit = |tag| {
                field
                    .children()
                    .find(|n| n.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
                    .parse::<u32>()
                    .unwrap()
            };
            mask |= (((1u64 << bit("bitWidth")) - 1) << bit("bitOffset")) as u32;
        }
        assert_eq!(
            Stm32g071Bus::flash_writable_mask(offset),
            mask,
            "{name} mask"
        );
        assert_eq!(
            b.peek(0x4002_2000 + offset, 4),
            // RM0444 §§3.7.8–15. Option loading replaces the peripheral reset values.
            Some(match offset {
                32 => 0xffff_e0aa,
                36 | 52 => 255,
                40 | 56 => 0,
                44 | 48 => 63,
                _ => parse("resetValue"),
            }),
            "{name} reset"
        );
    }
}

#[test]
fn syscfg_and_dbg_registers_match_svd() {
    let doc = Document::parse(include_str!(
        "../../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    ))
    .unwrap();
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1040, 1).unwrap();
    for (name, base) in [("SYSCFG", 0x4001_0000), ("DBG", 0x4001_5800)] {
        let p = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("peripheral")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(name))
            })
            .unwrap();
        for reg in p.descendants().filter(|n| n.has_tag_name("register")) {
            let child = |tag| {
                reg.children()
                    .find(|n| n.has_tag_name(tag))
                    .unwrap()
                    .text()
                    .unwrap()
            };
            let parse = |tag| {
                u32::from_str_radix(
                    child(tag).trim_start_matches("0x").trim_start_matches("0X"),
                    16,
                )
                .unwrap()
            };
            let offset = parse("addressOffset");
            let register_access = reg
                .children()
                .find(|n| n.has_tag_name("access"))
                .and_then(|n| n.text())
                .unwrap_or("read-write");
            let mut mask = 0;
            for field in reg.descendants().filter(|n| n.has_tag_name("field")) {
                let access = field
                    .children()
                    .find(|n| n.has_tag_name("access"))
                    .and_then(|n| n.text())
                    .unwrap_or(register_access);
                if access == "read-only" {
                    continue;
                }
                let bit = |tag| {
                    field
                        .children()
                        .find(|n| n.has_tag_name(tag))
                        .unwrap()
                        .text()
                        .unwrap()
                        .parse::<u32>()
                        .unwrap()
                };
                mask |= (((1u64 << bit("bitWidth")) - 1) << bit("bitOffset")) as u32;
            }
            let actual = if name == "SYSCFG" {
                // RM0444 §8.1.2 includes PVD_LOCK, missing from this SVD.
                if offset == 0x18 {
                    mask |= 4;
                }
                Stm32g071Bus::syscfg_writable_mask(offset)
            } else {
                Stm32g071Bus::dbg_writable_mask(offset)
            };
            assert_eq!(actual, mask, "{name}.{} mask", child("name"));
            let reset = if name == "DBG" && offset == 0 {
                0x460
            } else {
                parse("resetValue")
            };
            assert_eq!(
                b.peek(base + offset, 4),
                Some(reset),
                "{name}.{} reset",
                child("name")
            );
        }
    }
}
