use mimop_stm32h743::Part;
mod common;
use common::*;
use mimop_stm32h743::{silicon_map::PERIPHERAL_BASES, usart::UsartId};
use roxmltree::Node;
fn field<'a>(node: Node<'a, '_>, key: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(key))?.text()
}

fn number(node: Node<'_, '_>, key: &str) -> u32 {
    let s = field(node, key).unwrap();
    s.strip_prefix("0x").map_or_else(
        || s.parse().unwrap(),
        |hex| u32::from_str_radix(hex, 16).unwrap(),
    )
}

// Device-specific exceptions to the family SVD.
fn exception(block: &str, name: &str, reset: u32) -> u32 {
    match (block, name) {
        // RM0433 §§38.4.26–29, 41.5.19, 41.6.17 and 41.6.19 reset BKINE high.
        ("TIM1" | "TIM8" | "TIM15" | "TIM16" | "TIM17", k) if k == "AF1" || k.ends_with("_AF1") => {
            1
        }
        ("TIM1" | "TIM8", k) if k == "AF2" || k.ends_with("_AF2") => 1,
        // RM0433 §36.6.7 overrides the family SVD.
        ("HASH", "CSR0") => 2,
        // §8.7 oscillator and domain status sampled after immediate stabilization.
        // ICSCR shares HSICFGR's offset in the SVD. Rev V separates CSICFGR at +0x0c.
        ("RCC", "CR") => 0xc1a7,
        // RM0433 Tables 67–76, p.477. ART (AHB1 bit 14) is dual-core only.
        ("RCC", "AHB3LPENR" | "C1_AHB3LPENR") => 0xf001_5131,
        ("RCC", "AHB1LPENR" | "C1_AHB1LPENR") => 0x1e03_8023,
        ("RCC", "AHB2LPENR" | "C1_AHB2LPENR") => 0xe000_0271,
        ("RCC", "AHB4LPENR" | "C1_AHB4LPENR") => 0x3128_07ff,
        ("RCC", "APB3LPENR" | "C1_APB3LPENR") => 0x48,
        ("RCC", "APB1LLPENR" | "C1_APB1LLPENR") => 0xe8ff_c3ff,
        ("RCC", "APB1HLPENR" | "C1_APB1HLPENR") => 0x136,
        ("RCC", "APB2LPENR" | "C1_APB2LPENR") => 0x31d7_3033,
        ("RCC", "APB4LPENR" | "C1_APB4LPENR") => 0x21deaa,
        // §8.7 POR asserts POR, BOR, pin, both domains and CPU. SVD lists cleared flags.
        ("RCC", "RSR" | "C1_RSR") => 0xfa0000,
        // §6.8 Rev V reserved bit 6 reads high.
        ("PWR", "CR3") => 0x46,
        // §4 both banks power up locked, with the same programming parallelism.
        ("Flash", "CR1") => 0x31,
        ("Flash", n) if n.starts_with("WPSN_") => 255,
        ("Flash", n) if n.starts_with("PRAR_") || n.starts_with("SCAR_") => 0xfff,
        // RM0433 §4.9. SVD zeros omit OPTLOCK and factory options loaded at POR.
        ("Flash", "OPTCR" | "OPTCR_") => 1,
        // RM0433 Rev 9 Table 21 p.177 and §§20.6.22, 20.6.25 pp.786, 788.
        ("Flash", "BOOT_CURR" | "BOOT_PRGR" | "BOOT_CURR_" | "BOOT_PRGR_") => 0x1ff0_0800,
        ("EXTI", "CPUIMR2") => 0xfff5_ffff,
        ("EXTI", "CPUIMR3") => 0x018b_ffff,
        ("Flash", "OPTSR_CUR" | "OPTSR_PRG" | "OPTSR_CUR_" | "OPTSR_PRG_") => 0x0006_aad0,
        // The SVD describes an earlier die.
        ("DBGMCU", "IDC") => 0x20036450,
        // Rev V uses Cortex-M7 r1p1. The family SVD lists r0p1.
        ("CPU", "CPUID") => 0x411fc271,
        // Package straps and §2.6 factory boot address, not blank user options.
        ("SYSCFG", "PKGR") => 2,
        // §12.3.1 LQFP144 bonds PA0/PA1 and PC2_C/PC3_C.
        ("SYSCFG", "PMCR") => 0x0300_0000,
        ("SYSCFG", "UR2") => 0x08000000,
        // §6.8.6 rev V has a single overdrive switch. SVD includes reserved bits 3:1.
        ("SYSCFG", "PWRCR.ODEN") => 1,
        // §11.4 SWJ pins and analog defaults. All SVD ports inherit A.
        // IDR samples the SWJ bias resistors on undriven pads.
        ("GPIOA", "IDR") => 0xa000,
        ("GPIOB", "IDR") => 0x10,
        ("GPIOA", "PUPDR") => 0x64000000,
        ("GPIOB", "MODER") => 0xfffffebf,
        ("GPIOB", "OSPEEDR") => 0xc0,
        ("GPIOB", "PUPDR") => 0x100,
        (n, "MODER") if n.starts_with("GPIO") && n != "GPIOA" => u32::MAX,
        (n, "OSPEEDR" | "PUPDR") if n.starts_with("GPIO") && n != "GPIOA" => 0,
        _ => reset,
    }
}
#[test]
fn register_contracts() {
    check_part(Part::H743);
    check_part(Part::H753);
}
fn check_part(part: Part) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../third_party/cmsis-svd-stm32/stm32h7/STM32{part:?}.svd"
    ));
    if !path.exists() && std::env::var("MIMOP_REQUIRE_SVD").as_deref() != Ok("1") {
        return;
    }
    let xml = std::fs::read_to_string(path).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let peripherals = || doc.descendants().filter(|n| n.has_tag_name("peripheral"));
    let extra = if part == Part::H753 {
        mimop_stm32h743::silicon_map::H753_BASES
    } else {
        &[]
    };
    assert_eq!(peripherals().count(), PERIPHERAL_BASES.len() + extra.len());
    let bus = || Bus::with_part(part, Some(8000000), true);
    let mut b = bus();
    let mut count = 0;
    let mut reset = bus();
    let mut irq_words = [0u32; 5];
    use mimop_cortex_m::v7m::nvic::NvicGeometry;
    use mimop_stm32h743::{chip::Stm32h743, lenient_reset_values::RESET_VALUES};
    let cpu = doc.descendants().find(|n| n.has_tag_name("cpu")).unwrap();
    assert_eq!(number(cpu, "nvicPrioBits"), Stm32h743::PRIORITY_BITS);
    assert_eq!(field(cpu, "revision"), Some("r0p1"));
    assert_eq!(
        program(&[0xe7fe]).cpu_read32(0xe000ed00),
        Ok(exception("CPU", "CPUID", 0x410fc271))
    );
    for x in peripherals() {
        let n = field(x, "name").unwrap();
        let a = number(x, "baseAddress");
        assert!(
            PERIPHERAL_BASES.contains(&(a, n)) || extra.contains(&(a, n)),
            "{n}"
        );
        for irq in x.children().filter(|child| child.has_tag_name("interrupt")) {
            let i = number(irq, "value") as usize;
            if i == 79 {
                assert_eq!(field(irq, "name"), Some("CRYP"));
            }
            if i == 80 {
                // Both SVDs use the family name HASH_RNG, but only H753 includes HASH.
                assert_eq!(field(irq, "name"), Some("HASH_RNG"));
                assert_eq!(n, if part == Part::H753 { "HASH" } else { "RNG" });
            }
            irq_words[i / 32] |= 1 << (i % 32);
        }
        if n.starts_with("Ethernet_") {
            for reg in x.descendants().filter(|r| r.has_tag_name("register")) {
                let address = a + number(reg, "addressOffset");
                let implemented =
                    mimop_stm32_common::ip::eth::Eth::implemented(address - 0x40028000);
                assert_eq!(part.decode(address).is_none(), implemented, "{address:#x}");
                assert_eq!(b.read32(&(), address).is_ok(), implemented, "{address:#x}");
            }
            continue;
        }
        if n == "SYSCFG" {
            w(&mut b, R + 0xf4, 2);
        }
        if matches!(
            n,
            "DMA1"
                | "DMA2"
                | "DMAMUX1"
                | "MDMA"
                | "BDMA"
                | "DMAMUX2"
                | "FMC"
                | "QUADSPI"
                | "RNG"
                | "HASH"
                | "CRYP"
        ) {
            assert_eq!(part.decode(a), None);
            w(&mut b, R + 0xd8, 3);
            w(&mut b, R + 0xe0, 1 << 21);
            w(&mut b, R + 0xd4, 4097);
            w(&mut b, R + 0xdc, 112);
            for irq in x.children().filter(|c| c.has_tag_name("interrupt")) {
                let name = field(irq, "name").unwrap();
                let i = number(irq, "value") as usize;
                if let Some((prefix, s)) = name.split_once("_STR") {
                    // The family SVD lists DMA_STR2..6 under DMA2.
                    let d = if prefix == "DMA2" {
                        0x40020400
                    } else {
                        0x40020000
                    };
                    let cr = d + 16 + 24 * s.parse::<u32>().unwrap();
                    let mut test = bus();
                    w(&mut test, R + 0xd8, 3);
                    w(&mut test, cr + 4, 1);
                    w(&mut test, cr, 0x85);
                    assert!(test.irq_line(i), "{name}");
                } else if n == "MDMA" {
                    assert_eq!(i, 122);
                    assert!(!b.irq_line(i));
                } else if n == "BDMA" {
                    assert_eq!(
                        i,
                        129 + name
                            .strip_prefix("BDMA_CH")
                            .unwrap()
                            .parse::<usize>()
                            .unwrap()
                    );
                } else if n == "DMAMUX2" {
                    assert_eq!(i, 128);
                    assert!(!b.irq_line(i));
                } else if n == "DMAMUX1" {
                    assert_eq!(i, 102);
                    assert!(!b.irq_line(i));
                }
            }
        } else if n.starts_with("LPTIM") {
            assert_eq!(part.decode(a), None);
            w(&mut b, R + 0xe8, 1 << 9);
            w(&mut b, R + 0xf4, 15 << 9);
        } else if n.starts_with("TIM") {
            w(&mut b, R + 0xe8, 0x1ff);
            w(&mut b, R + 0xf0, 0x70003);
        } else if n.starts_with("GPIO") {
            w(&mut b, R + 0xe0, 0x7ff)
        } else if let Some(id) = UsartId::ALL.into_iter().find(|i| i.base() == a) {
            assert_eq!(
                id.irq(),
                number(
                    x.descendants()
                        .find(|d| d.has_tag_name("interrupt"))
                        .unwrap(),
                    "value"
                ) as usize
            );
            w(&mut b, R + 0xe8, 0xc01e0000);
            w(&mut b, R + 0xf0, 48);
            w(&mut b, R + 244, 8);
        } else if n.starts_with("SPI") || n.starts_with("I2C") {
            use mimop_stm32h743::{i2c::I2cId, spi::SpiId};
            let (base, (en, bit), (sel, shift), irqs) = if n.starts_with("SPI") {
                let id = SpiId::ALL.into_iter().find(|id| id.name() == n).unwrap();
                (
                    id.base(),
                    id.gate(),
                    id.selector(),
                    vec![(n.to_owned(), id.irq())],
                )
            } else {
                let id = I2cId::ALL.into_iter().find(|id| id.name() == n).unwrap();
                (
                    id.base(),
                    id.gate(),
                    id.selector(),
                    vec![
                        (format!("{n}_EV"), id.ev_irq()),
                        (format!("{n}_ER"), id.er_irq()),
                    ],
                )
            };
            assert_eq!(a, base);
            for (name, irq) in irqs {
                let node = x
                    .children()
                    .find(|i| i.has_tag_name("interrupt") && field(*i, "name") == Some(&name))
                    .unwrap();
                assert_eq!(number(node, "value") as usize, irq);
            }
            let rcc = peripherals()
                .find(|p| field(*p, "name") == Some("RCC"))
                .unwrap();
            let selector = match n {
                "SPI1" | "SPI2" | "SPI3" => "SPI123SEL",
                "SPI4" | "SPI5" => "SPI45SEL",
                "SPI6" => "SPI6SEL",
                "I2C4" => "I2C4SEL",
                _ => "I2C123SEL",
            };
            let reg = rcc
                .descendants()
                .find(|d| d.has_tag_name("register") && number(*d, "addressOffset") == sel)
                .unwrap();
            let f = reg
                .descendants()
                .find(|d| field(*d, "name") == Some(selector))
                .unwrap();
            assert_eq!(number(f, "bitOffset"), shift);
            assert_eq!(
                number(f, "bitWidth"),
                if n.starts_with("SPI") { 3 } else { 2 }
            );
            for (off, suffix) in [(en, "EN"), (en - 0x58, "RST"), (en + 0x28, "LPEN")] {
                let reg = rcc
                    .descendants()
                    .find(|d| d.has_tag_name("register") && number(*d, "addressOffset") == off)
                    .unwrap();
                let name = format!("{n}{suffix}");
                let f = reg
                    .descendants()
                    .find(|d| field(*d, "name") == Some(&name))
                    .unwrap();
                assert_eq!(number(f, "bitOffset"), bit);
            }
            assert_eq!(part.decode(a), None);
            w(&mut b, R + en, 1 << bit);
        } else if n.starts_with("OTG1_HS_") || n.starts_with("OTG2_HS_") {
            assert_eq!(part.decode(a), None);
            if n.ends_with("_GLOBAL") {
                let bit = if n.starts_with("OTG1") { 25 } else { 27 };
                w(&mut b, R + 0xd8, 1 << bit);
                assert_eq!(r(&mut b, a + 0x3c), 0x2300);
                assert_eq!(r(&mut b, a + 0x10), 1 << 31);
            }
            continue;
        } else if n.starts_with("SAI") || n == "SPDIFRX" {
            // RM0433 §§51–52. Enable the bus clock before checking register resets.
            assert_eq!(part.decode(a), None);
            let (en, bit) = match n {
                "SPDIFRX" => (0xe8, 16),
                "SAI1" => (0xf0, 22),
                "SAI2" => (0xf0, 23),
                "SAI3" => (0xf0, 24),
                "SAI4" => (0xf4, 21),
                _ => unreachable!(),
            };
            w(&mut b, R + en, 1 << bit);
        } else if n == "CRC" {
            assert_eq!(part.decode(a), None);
            w(&mut b, R + 0xe0, 1 << 19);
        } else if n == "IWDG" {
            assert_eq!(part.decode(a), None);
            for (off, expected) in [(4, 0), (8, 0xfff), (12, 0), (16, 0xfff)] {
                assert_eq!(r(&mut b, a + off), expected);
            }
            continue;
        } else if n == "WWDG" {
            assert_eq!(part.decode(a), None);
            const APB3ENR: u32 = R + 0xe4;
            const WWDG1EN: u32 = 1 << 6;
            const CFR: u32 = 4;
            // RM0433 §44.5.2 overrides the two-bit SVD field.
            const WDGTB: u32 = 7 << 11;
            w(&mut b, APB3ENR, WWDG1EN);
            assert_eq!(r(&mut b, a), 0x7f);
            assert_eq!(r(&mut b, a + CFR), 0x7f);
            w(&mut b, a + CFR, WDGTB);
            assert_eq!(r(&mut b, a + CFR), WDGTB);
            continue;
        } else if n.starts_with("HRTIM_") {
            assert_eq!(part.decode(a), None);
            w(&mut b, R + 0xf0, 1 << 29);
            // RM0433 §§37.5.6 and 37.5.17 specify FFDF, unlike the SVD.
            if n != "HRTIM_Common" {
                assert_eq!(r(&mut b, a + 20), 0xffdf);
            }
            continue;
        } else if n == "DFSDM" {
            assert_eq!(part.decode(a), None);
            // RM0433 §§30.7–8 use a 0x20 channel stride, unlike the SVD.
            w(&mut b, R + 0xf0, 1 << 28);
            for i in 0..8 {
                assert_eq!(r(&mut b, a + 32 * i), 0);
            }
            for i in 0..4 {
                assert_eq!(r(&mut b, a + 0x108 + 128 * i), 0xff0000);
                assert_eq!(r(&mut b, a + 0x110 + 128 * i), 1);
            }
            continue;
        } else if matches!(n, "COMP1" | "VREFBUF" | "OPAMP") {
            assert_eq!(part.decode(a), None);
            let (enr, bit) = match n {
                "COMP1" => (0xf4, 14),
                "VREFBUF" => (0xf4, 15),
                _ => (0xec, 4),
            };
            w(&mut b, R + enr, 1 << bit);
        } else if n.starts_with("RAMECC") || n == "DAC" {
            assert_eq!(part.decode(a), None);
            if n == "DAC" {
                w(&mut b, R + 0xe8, 1 << 29);
            }
        } else if n == "RTC" {
            assert_eq!(part.decode(a), None);
            const APB4ENR: u32 = R + 0xf4;
            const RTCAPBEN: u32 = 1 << 16;
            w(&mut b, APB4ENR, RTCAPBEN);
        } else if n.starts_with("ADC") {
            assert_eq!(part.decode(a), None);
            w(&mut b, R + 0xd8, 32);
            w(&mut b, R + 0xe0, 1 << 24);
        } else if !matches!(
            n,
            "AXI" | "EXTI" | "RCC" | "PWR" | "SYSCFG" | "Flash" | "DBGMCU"
        ) {
            assert_eq!(part.decode(a), Some((n, a, a)));
            continue;
        }
        if n.starts_with("TIM") || n == "EXTI" {
            assert_eq!(part.decode(a), None);
            for irq in x.children().filter(|c| c.has_tag_name("interrupt")) {
                let name = field(irq, "name").unwrap();
                let i = number(irq, "value") as usize;
                let mut test = bus();
                if n == "EXTI" {
                    if !name.starts_with("EXTI") {
                        continue;
                    }
                    let line = name.split('_').next().unwrap()[4..].parse::<u32>().unwrap();
                    w(&mut test, a + 128, 1 << line);
                    w(&mut test, a + 8, 1 << line);
                } else {
                    let flag = if name.contains("BRK") {
                        128
                    } else if name.contains("TRG") {
                        64
                    } else if name.ends_with("CC") {
                        2
                    } else {
                        1
                    };
                    w(&mut test, R + 0xe8, 0x1ff);
                    w(&mut test, R + 0xf0, 0x70003);
                    w(&mut test, a + 12, flag);
                    w(&mut test, a + 20, flag);
                    if let Some(shared) = name
                        .split('_')
                        .next_back()
                        .filter(|s| s.starts_with("TIM1") && name.starts_with("TIM8"))
                    {
                        let base = PERIPHERAL_BASES
                            .iter()
                            .find(|(_, n)| *n == shared)
                            .unwrap()
                            .0;
                        w(&mut test, base + 12, 1);
                        w(&mut test, base + 20, 1);
                        assert!(test.irq_line(i));
                        w(&mut test, a + 16, 0);
                        assert!(test.irq_line(i), "{shared}");
                        w(&mut test, base + 16, 0);
                        assert!(!test.irq_line(i));
                        w(&mut test, a + 20, flag);
                    }
                }
                assert!(test.irq_line(i), "{name}");
            }
        }
        let source = x.attribute("derivedFrom").map_or(x, |s| {
            peripherals()
                .find(|p| field(*p, "name") == Some(s))
                .unwrap()
        });
        for reg in source.descendants().filter(|d| d.has_tag_name("register")) {
            let k = field(reg, "name").unwrap();
            let o = number(reg, "addressOffset");
            // Table 447 ends at DIR. Keep the SVD-only identification words unmapped.
            if n == "SPDIFRX" && matches!(o, 0x3f4 | 0x3f8 | 0x3fc) {
                assert!(b.read32(&(), a + o).is_err());
                continue;
            }
            // RM0433 §51.3 excludes PDM registers on SAI2 and SAI3 despite SVD inheritance.
            if matches!(n, "SAI2" | "SAI3") && matches!(o, 68 | 72) {
                assert!(b.read32(&(), a + o).is_err());
                continue;
            }
            // RM0433 §§3.2, 3.4.6 reserve FDRH on 32-bit RAM.
            if n.starts_with("RAMECC")
                && k.ends_with("FDRH")
                && !(n == "RAMECC1" && matches!(o, 0x30 | 0x50))
            {
                assert!(b.read32(&(), a + o).is_err());
                continue;
            }
            // RM0433 §3.4.7 fixes the monitor stride, including M2–4FECR.
            let o = if n.starts_with("RAMECC") {
                match (k, o) {
                    ("M2FECR", 0x58) => 0x54,
                    ("M3FECR", 0x7c) => 0x74,
                    ("M4FECR", 0x90) => 0x94,
                    _ => o,
                }
            } else {
                o
            };
            if matches!((n, o), ("RCC", 8 | 0x64..=0x6c | 0xa0) | ("PWR", 32..))
                || n == "SYSCFG" && !matches!(o, 4 | 8..=20 | 32 | 44 | 0x124 | 0x308)
                || k == "ICSCR"
            {
                continue;
            }
            // RM0433 Rev 9 §2.2.4. The SVD puts TARG7 in reserved space
            // and repeats PERIPH_ID_4's reset value for every AXI register.
            let o = if (n, k) == ("AXI", "AXI_TARG7_FN_MOD_ISS_BM") {
                assert_eq!(o, 0x800c);
                0x8008
            } else {
                o
            };
            // RM0433 §25.6 supersedes the six older SVD defaults per converter.
            // RM0433 §§26.7.15, 27. Factory trim is device-specific.
            let expected = if n == "DAC" && o == 0x38 {
                0x0010_0010
            } else if n == "VREFBUF" && o == 4 {
                32
            } else if n.starts_with("TIM") && o == 44 {
                if matches!(n, "TIM2" | "TIM5") {
                    u32::MAX
                } else {
                    65535
                }
            } else if matches!(n, "ADC1" | "ADC2" | "ADC3") {
                match o {
                    8 => 1 << 29,
                    12 => 1 << 31,
                    32 => 0,
                    36 | 180 | 188 => 0x03ff_ffff,
                    _ => number(reg, "resetValue"),
                }
            } else if o == 0x1c && UsartId::ALL.into_iter().any(|id| id.base() == a) {
                // RM0433 §§48.8.9, 49.7.7 pp.2089,2145. CTS reflects the inverted pad level even at reset.
                number(reg, "resetValue") | 1 << 10
            } else if n == "OPAMP" && matches!(o % 16, 4 | 8) {
                // RM0433 §§29.6.2–3. The factory codes differ between parts.
                0x1010
            } else if n == "AXI" {
                assert_eq!(number(reg, "resetValue"), 4);
                match o {
                    0x1fd0 => 4,
                    0x1fe0..=0x1ffc => {
                        [0, 0xb4, 0x2b, 0, 0x0d, 0xf0, 5, 0xb1][((o - 0x1fe0) / 4) as usize]
                    }
                    _ => 0,
                }
            } else {
                exception(n, k, number(reg, "resetValue"))
            };
            let actual = if n == "RCC" {
                r(&mut reset, a + o)
            } else {
                r(&mut b, a + o)
            };
            assert_eq!(actual, expected, "{n}.{k}");
            if n.ends_with("_Common") && matches!(o, 12 | 16) {
                halt(&mut b, "ADC dual data");
            }
            if n == "CRYP" {
                let access = match o {
                    0 => None,
                    4 | 12 | 24 | 28 => Some("read-only"),
                    32..=60 => Some("write-only"),
                    _ => Some("read-write"),
                };
                assert_eq!(field(reg, "access"), access, "{k}");
                if access == Some("write-only") {
                    w(&mut b, a + o, u32::MAX);
                    assert_eq!(r(&mut b, a + o), 0)
                }
            }
            if n == "HASH" {
                let access = match o {
                    0 | 8 | 0x24 => None,
                    0xc..=0x1c | 0x310..=0x32c => Some("read-only"),
                    _ => Some("read-write"),
                };
                assert_eq!(field(reg, "access"), access, "{k}");
                if access == Some("read-only") {
                    w(&mut b, a + o, u32::MAX);
                    assert_eq!(r(&mut b, a + o), 0)
                }
                if access.is_none() {
                    for f in reg.descendants().filter(|f| f.has_tag_name("field")) {
                        let expected = match field(f, "name").unwrap() {
                            "INIT" | "DCAL" => "write-only",
                            "BUSY" | "DMAS" | "NBW" | "DINNE" => "read-only",
                            _ => "read-write",
                        };
                        assert_eq!(field(f, "access"), Some(expected), "{k}");
                    }
                }
            }
            if n == "AXI" || (n, k) == ("SYSCFG", "PMCR") {
                let mask = if field(reg, "access") == Some("read-only") {
                    0
                } else {
                    reg.descendants()
                        .filter(|f| f.has_tag_name("field"))
                        .fold(0, |v, f| {
                            v | ((1 << number(f, "bitWidth")) - 1) << number(f, "bitOffset")
                        })
                };
                for bits in [u32::MAX, 0] {
                    w(&mut b, a + o, bits);
                    assert_eq!(
                        r(&mut b, a + o),
                        (actual & !mask) | (bits & mask),
                        "{n}.{k}"
                    );
                }
            }
            if (n, k) == ("SYSCFG", "PWRCR") {
                let od = reg
                    .descendants()
                    .find(|f| field(*f, "name") == Some("ODEN"))
                    .unwrap();
                let mask = ((1 << number(od, "bitWidth")) - 1) << number(od, "bitOffset");
                assert_eq!(mask, 15);
                w(&mut b, P + 12, 2);
                w(&mut b, P + 24, 0xc000);
                w(&mut b, a + o, mask);
                assert_eq!(r(&mut b, a + o), exception(n, "PWRCR.ODEN", mask));
                w(&mut b, a + o, 0);
                assert_eq!(b.take_unsupported(), None);
            }
            if n == "RCC" && matches!(o,0x7c..=0x9c|0xa8|0xd4..=0x11c|0x134..=0x17c)
                || n == "DBGMCU" && o != 0
            {
                let mask = reg
                    .descendants()
                    .filter(|f| f.has_tag_name("field"))
                    .fold(0, |v, f| {
                        v | (u32::MAX >> (32 - number(f, "bitWidth"))) << number(f, "bitOffset")
                    });
                // CPURST deliberately stops execution.
                let bits = if k == "AHB3RSTR" {
                    0x7fff_ffff
                } else {
                    u32::MAX
                };
                w(&mut reset, a + o, bits);
                assert_eq!(r(&mut reset, a + o), mask & bits, "{n}.{k}");
                w(&mut reset, a + o, actual);
            }
            count += 1;
        }
    }
    let mut system = mimop_stm32h743::system::Stm32h743System::with_part(part, None);
    // RM0433 §19.1.2 Table 147. Both SVDs omit the shared RAMECC IRQ.
    irq_words[145 / 32] |= 1 << (145 % 32);
    for (i, word) in irq_words.into_iter().enumerate() {
        let address = 0xe000e100 + i as u32 * 4;
        system.cpu_write32(address, !0).unwrap();
        assert_eq!(system.cpu_read32(address), Ok(word));
    }
    assert_eq!(reset.take_unsupported(), None);
    assert!(RESET_VALUES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    let security_registers = if part == Part::H753 { 72 + 36 } else { 0 };
    let ramecc_registers = 3 + 12 * 5 + 2;
    let dac_registers = 20;
    let comp_registers = 5;
    let opamp_registers = 6;
    let vref_registers = 2;
    let rtc_registers = 19 + 32;
    let crc_registers = 5;
    let lptim_registers = 5 * 9;
    let sai_registers = 4 * (1 + 2 * 8) + 2 * 2;
    let spdifrx_registers = 7 + 2; // Three DR layouts share one address.
    assert_eq!(
        count
            - security_registers
            - ramecc_registers
            - dac_registers
            - comp_registers
            - opamp_registers
            - vref_registers
            - rtc_registers
            - crc_registers
            - lptim_registers
            - sai_registers
            - spdifrx_registers,
        47 + 647 + 104 + 28 + 24 + 3 + 1 + 42 + 20 + 12 + 209 + 1 + 6 * 14 + 4 * 11 + 13 + 107
    );
}

// RM0433 §§51–52. Lenient MMIO must never shadow the audio engines.
#[test]
fn audio_windows() {
    for &(base, name) in PERIPHERAL_BASES {
        if name.starts_with("SAI") || name == "SPDIFRX" {
            assert!(!mimop_stm32h743::silicon_map::unmodelled_slave(base));
        }
    }
}
