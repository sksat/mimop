//! RM0008 Rev 21 medium-density register contracts against the family-wide SVD.
use mimop_stm32f103::{
    afio::{self, Afio},
    dbgmcu::{self, Dbgmcu},
    exti::{self, Exti},
    flash_interface::{self, FlashInterface},
    gpio::{self, GpioPort, PortId},
    lenient_reset_values::RESET_VALUES,
    pwr::{self, Pwr},
    rcc::{self, Rcc},
    silicon_map,
    usart::{self, Usart, UsartId},
};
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

fn mask(r: Node<'_, '_>) -> u32 {
    r.descendants()
        .filter(|f| {
            f.has_tag_name("field")
                && field(*f, "access").or_else(|| field(r, "access")) != Some("read-only")
        })
        .fold(0, |bits, f| {
            bits | (u32::MAX >> (32 - number(f, "bitWidth"))) << number(f, "bitOffset")
        })
}
// RM0008 §7.3 excludes high/XL-density gates. CSR flags clear only via RMVF.
// §31.6.1 fixes the part and revision. F103.svd already gives USART_SR = 0xc0.
fn exceptions(block: &str, name: &str, reset: u32, mask: u32) -> (u32, u32) {
    match (block, name) {
        ("TIM1" | "TIM2" | "TIM3" | "TIM4", "ARR") => (0xffff, mask),
        ("RCC", "APB2ENR" | "APB2RSTR") => (reset, mask & 0x5e7d),
        ("RCC", "APB1ENR" | "APB1RSTR") => (reset, mask & 0x1ae64807),
        ("RCC", "AHBENR") => (reset, mask & 0x55),
        ("RCC", "CSR") => (reset, mask & 0x01000001),
        // The family SVD includes XL-density remaps absent on C8 (RM0008 §9.4.7).
        ("AFIO", "MAPR2") => (reset, 0),
        // RM0008 §11.12.3 reserves DMA and TSVREFE on ADC2.
        ("ADC2", "CR2") => (reset, mask & !0x800100),
        // The SVD supplies zero placeholders for every bxCAN reset value.
        // RM0008 §24 and RM0390 §30.9 specify sleep and empty mailboxes.
        ("CAN1", "CAN_MCR") => (0x10002, mask),
        ("CAN1", "CAN_MSR") => (0xc02, mask),
        ("CAN1", "CAN_TSR") => (0x1c00_0000, mask),
        ("CAN1", "CAN_BTR") => (0x0123_0000, mask),
        ("CAN1", "CAN_FMR") => (0x2a1c_0e01, mask),
        ("DBG", "IDCODE") => (0x20036410, mask),
        _ => (reset, mask),
    }
}

#[test]
fn register_contracts() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32f1/STM32F103.svd"
    );
    let xml = match std::fs::read_to_string(path) {
        Ok(xml) => xml,
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && std::env::var("MIMOP_REQUIRE_SVD").as_deref() != Ok("1") =>
        {
            return;
        }
        Err(e) => panic!("Cannot read {path}: {e}"),
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let peripheral = |name: &str| {
        doc.descendants()
            .find(|n| n.has_tag_name("peripheral") && field(*n, "name") == Some(name))
            .unwrap()
    };
    let mut resets = std::collections::BTreeMap::new();
    let mut checked = 0;
    use mimop::bus::BusAccessor;
    let mut bus = mimop_stm32f103::bus::Stm32f103Bus::new(None);
    bus.write32(&(), 0x40021014, 64).unwrap();
    bus.write32(&(), 0x4002101c, 1 << 27 | 1 << 25).unwrap();
    for &(base, block) in silicon_map::PERIPHERAL_BASES {
        let p = peripheral(block);
        assert_eq!(number(p, "baseAddress"), base, "{block}");
        let parent = p.attribute("derivedFrom").map_or(p, peripheral);
        for r in parent.descendants().filter(|n| n.has_tag_name("register")) {
            let name = field(r, "name").unwrap();
            let offset = number(r, "addressOffset");
            let reset = number(r, "resetValue");
            if reset != 0 {
                resets.insert(base + offset, reset);
            }
            if silicon_map::unmodelled_slave(base) {
                continue;
            }
            let expected = exceptions(block, name, reset, mask(r));
            macro_rules! contract {
                ($module:ident, $ty:ty, $read:expr, $($reg:ident),+) => {{
                    let model_offset = match name {
                        $(stringify!($reg) => $module::reg::$reg,)+
                        _ => panic!("{block}.{name}"),
                    };
                    (model_offset, $read, <$ty>::writable_mask(model_offset))
                }};
            }
            let actual = match block {
                "CAN1" => {
                    let bits = match offset {
                        0 => 0x180ff,
                        4 => 0x1c,
                        8 => 0x008f_8f8f,
                        12 | 16 => 0x38,
                        20 => 0x38f7f,
                        24 => 0x70,
                        28 => 0xc37f_03ff,
                        0x184 | 0x194 | 0x1a4 => 0xffff_010f,
                        0x180..=0x1ac | 0x240..=0x2ac => u32::MAX,
                        0x1b0..=0x1cc => 0,
                        0x200 => 1,
                        0x204 | 0x20c | 0x214 | 0x21c => 0x3fff,
                        _ => panic!("{block}.{name}"),
                    };
                    let value = bus.read32(&(), base + offset).unwrap();
                    assert!(bus.take_unsupported().is_none(), "{block}.{name}");
                    (offset, value, bits)
                }
                "RTC" | "CRC" | "BKP" => {
                    // RM0008 §6 and STM32F103xB reserve the first word. The family
                    // SVD lists offsets relative to DR1 and includes high-density DR11–42.
                    if block == "BKP" && offset >= 0x3c {
                        continue;
                    }
                    let (o, bits) = match (block, name) {
                        ("RTC", "CRH") => (0, 7),
                        ("RTC", "CRL") => (4, 31),
                        ("RTC", "PRLH") => (8, 15),
                        ("RTC", "PRLL") => (12, 65535),
                        ("RTC", "DIVH") => (16, 0),
                        ("RTC", "DIVL") => (20, 0),
                        ("RTC", "CNTH") => (24, 65535),
                        ("RTC", "CNTL") => (28, 65535),
                        ("RTC", "ALRH") => (32, 65535),
                        ("RTC", "ALRL") => (36, 65535),
                        ("CRC", "DR") => (0, !0),
                        ("CRC", "IDR") => (4, 255),
                        ("CRC", "CR") => (8, 1),
                        ("BKP", "RTCCR") => (40, 1023),
                        ("BKP", "CR") => (44, 3),
                        ("BKP", "CSR") => (48, 7),
                        ("BKP", n) => ((n[2..].parse::<u32>().unwrap() - 1) * 4, 65535),
                        _ => panic!("{block}.{name}"),
                    };
                    let addr = base + o + if block == "BKP" { 4 } else { 0 };
                    (o, bus.read32(&(), addr).unwrap(), bits)
                }
                "USB" => {
                    let device = mimop_stm32_common::ip::usb_fs::Device::default();
                    let (off, fields) = match name {
                        "CNTR" => (0x40, 0xff1f),
                        "ISTR" => (0x44, 0xff1f),
                        "FNR" => (0x48, 0),
                        "DADDR" => (0x4c, 0xff),
                        "BTABLE" => (0x50, 0xfff8),
                        _ => (
                            4 * name
                                .strip_prefix("EP")
                                .unwrap()
                                .strip_suffix("R")
                                .unwrap()
                                .parse::<u32>()
                                .unwrap(),
                            0xffff,
                        ),
                    };
                    // The SVD includes the read-only SETUP, CTR, DIR and EP_ID fields.
                    (off, u32::from(device.read(off as u16).unwrap()), fields)
                }
                "IWDG" => {
                    use mimop_stm32_common::ip::iwdg::*;
                    let mut w = Iwdg::new(F1);
                    let off = match name {
                        "KR" => KR,
                        "PR" => PR,
                        "RLR" => RLR,
                        "SR" => SR,
                        _ => panic!("{block}.{name}"),
                    };
                    let initial = w.read(off);
                    let writable = if off == KR {
                        u16::MAX.into()
                    } else {
                        w.write(KR, 0x5555, !0);
                        w.write(off, !0, !0);
                        w.read(off)
                    };
                    (off, initial, writable)
                }
                "WWDG" => {
                    use mimop_stm32_common::ip::wwdg::*;
                    let mut w = Wwdg::new(F1);
                    let off = match name {
                        "CR" => CR,
                        "CFR" => CFR,
                        "SR" => SR,
                        _ => panic!("{block}.{name}"),
                    };
                    let initial = w.read(off);
                    w.write(off, !0, !0);
                    let ewif = 1;
                    (off, initial, if off == SR { ewif } else { w.read(off) })
                }
                "ADC1" | "ADC2" => {
                    use mimop_stm32f103::{
                        adc::{Adc, reg::*},
                        memory_map::*,
                    };
                    let second = block == "ADC2";
                    assert_eq!(base, if second { ADC2_BASE } else { ADC1_BASE });
                    let adc = Adc::new(second);
                    let o = match name {
                        "SR" => SR,
                        "CR1" => CR1,
                        "CR2" => CR2,
                        "SMPR1" => SMPR1,
                        "SMPR2" => SMPR2,
                        "JOFR1" => JOFR1,
                        "JOFR2" => JOFR2,
                        "JOFR3" => JOFR3,
                        "JOFR4" => JOFR4,
                        "HTR" => HTR,
                        "LTR" => LTR,
                        "SQR1" => SQR1,
                        "SQR2" => SQR2,
                        "SQR3" => SQR3,
                        "JSQR" => JSQR,
                        "JDR1" => JDR1,
                        "JDR2" => JDR2,
                        "JDR3" => JDR3,
                        "JDR4" => JDR4,
                        "DR" => DR,
                        _ => panic!("{name}"),
                    };
                    (o, adc.peek(o), adc.writable_mask(o))
                }
                "DMA1" => {
                    use mimop_stm32_common::ip::dma_channel::{ChannelDma, reg::*};
                    use mimop_stm32f103::memory_map::DMA1_BASE;
                    assert_eq!(base, DMA1_BASE);
                    let o = match name {
                        "ISR" => ISR,
                        "IFCR" => IFCR,
                        _ => {
                            let (kind, n) = name.split_at(name.len() - 1);
                            CHANNEL_BASE
                                + (n.parse::<u32>().unwrap() - 1) * CHANNEL_STRIDE
                                + match kind {
                                    "CCR" => 0,
                                    "CNDTR" => 4,
                                    "CPAR" => 8,
                                    "CMAR" => 12,
                                    _ => panic!("{name}"),
                                }
                        }
                    };
                    (
                        o,
                        ChannelDma::<7>::new().read(o),
                        ChannelDma::<7>::writable_mask(o),
                    )
                }
                _ if block.starts_with("TIM") => {
                    use mimop_stm32f103::tim::{Tim, TimId, reg};
                    let id = TimId::ALL.into_iter().find(|id| id.base() == base).unwrap();
                    let timer = Tim::new(id);
                    let o = match name.split('_').next().unwrap() {
                        "CR1" => reg::CR1,
                        "CR2" => reg::CR2,
                        "SMCR" => reg::SMCR,
                        "DIER" => reg::DIER,
                        "SR" => reg::SR,
                        "EGR" => reg::EGR,
                        "CCMR1" => reg::CCMR1,
                        "CCMR2" => reg::CCMR2,
                        "CCER" => reg::CCER,
                        "CNT" => reg::CNT,
                        "PSC" => reg::PSC,
                        "ARR" => reg::ARR,
                        "CCR1" => reg::CCR1,
                        "CCR2" => reg::CCR2,
                        "CCR3" => reg::CCR3,
                        "CCR4" => reg::CCR4,
                        "DCR" => reg::DCR,
                        "DMAR" => reg::DMAR,
                        "RCR" => reg::RCR,
                        "BDTR" => reg::BDTR,
                        _ => panic!("{name}"),
                    };
                    (o, timer.peek(o), timer.writable_mask(o))
                }
                "PWR" => contract!(pwr, Pwr, Pwr::default().read(offset), CR, CSR),
                "RCC" => contract!(
                    rcc,
                    Rcc,
                    Rcc::new(None).read(offset),
                    CR,
                    CFGR,
                    CIR,
                    APB2RSTR,
                    APB1RSTR,
                    AHBENR,
                    APB2ENR,
                    APB1ENR,
                    BDCR,
                    CSR
                ),
                "FLASH" => contract!(
                    flash_interface,
                    FlashInterface,
                    FlashInterface::new().read(offset),
                    ACR,
                    KEYR,
                    OPTKEYR,
                    SR,
                    CR,
                    AR,
                    OBR,
                    WRPR
                ),
                "DBG" => contract!(dbgmcu, Dbgmcu, Dbgmcu::new().read(offset), IDCODE, CR),
                "AFIO" => contract!(
                    afio,
                    Afio,
                    Afio::new().read(offset),
                    EVCR,
                    MAPR,
                    EXTICR1,
                    EXTICR2,
                    EXTICR3,
                    EXTICR4,
                    MAPR2
                ),
                "EXTI" => contract!(
                    exti,
                    Exti,
                    Exti::new().read(offset),
                    IMR,
                    EMR,
                    RTSR,
                    FTSR,
                    SWIER,
                    PR
                ),
                _ if block.starts_with("GPIO") => {
                    let id = PortId::ALL.into_iter().find(|p| p.base() == base).unwrap();
                    contract!(
                        gpio,
                        GpioPort,
                        GpioPort::new(id).read(offset),
                        CRL,
                        CRH,
                        IDR,
                        ODR,
                        BSRR,
                        BRR,
                        LCKR
                    )
                }
                _ if block.starts_with("USART") => {
                    assert!(UsartId::ALL.iter().any(|id| id.base() == base));
                    let (o, v, _) = contract!(
                        usart,
                        Usart,
                        Usart::new().read(offset, mimop::time::Tick(0)),
                        SR,
                        DR,
                        BRR,
                        CR1,
                        CR2,
                        CR3,
                        GTPR
                    );
                    (o, v, usart::writable_mask(offset))
                }
                _ => panic!("{block}"),
            };
            assert_eq!(actual, (offset, expected.0, expected.1), "{block}.{name}");
            checked += 1;
        }
    }
    assert_eq!(checked, 350);
    assert_eq!(resets.into_iter().collect::<Vec<_>>(), RESET_VALUES);
}
