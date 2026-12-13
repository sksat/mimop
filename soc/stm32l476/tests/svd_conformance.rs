use essiun_core::bus::BusAccessor;
use essiun_stm32l476::{bus::Stm32l476Bus, nvic::*, silicon_map::*};
#[test]
fn all_slaves_and_vectors() {
    let xml = include_str!("../../../third_party/cmsis-svd-stm32/stm32l4/STM32L476.svd");
    let doc = roxmltree::Document::parse(xml).unwrap();
    let mut bases = vec![];
    let mut names = [None; 83];
    let mut mask = [0; 3];
    for node in doc
        .descendants()
        .filter(|n| n.has_tag_name("peripheral") || n.has_tag_name("interrupt"))
    {
        let field = |key: &str| {
            node.children()
                .find(|c| c.has_tag_name(key))
                .unwrap()
                .text()
                .unwrap()
                .trim()
        };
        if node.has_tag_name("interrupt") {
            let i = field("value").parse::<usize>().unwrap();
            names[i] = Some(field("name"));
            mask[i / 32] |= 1 << (i % 32);
        } else {
            let base =
                u32::from_str_radix(field("baseAddress").trim_start_matches("0x"), 16).unwrap();
            bases.push((base, field("name")));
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
fn lqfp64_bonding() {
    use essiun_stm32l476::gpio::{GpioPortInstance, PortId};
    let xml = include_str!("../../../third_party/stm32-open-pin-data/mcu/STM32L476R(C-E-G)Tx.xml");
    let doc = roxmltree::Document::parse(xml).unwrap();
    let mut pads = [0u16; 8];
    for node in doc.descendants().filter(|n| n.has_tag_name("Pin")) {
        let name = node.attribute("Name").unwrap();
        if let Some(pin) = name.strip_prefix('P') {
            let number = pin[1..]
                .split([' ', '-'])
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            pads[(pin.as_bytes()[0] - b'A') as usize] |= 1 << number;
        }
    }
    assert_eq!(PortId::ALL.map(|id| id.capabilities().pads), pads);
}

#[test]
fn channel_selector_and_counter_widths() {
    use essiun_stm32l476::memory_map::*;
    let mut b = Stm32l476Bus::new(true);
    b.write32(&(), RCC_BASE + 0x48, 3).unwrap();
    b.write32(&(), RCC_BASE + 0x58, 63).unwrap();
    for d in [DMA1_BASE, DMA2_BASE] {
        b.write32(&(), d + 0xa8, !0).unwrap();
        assert_eq!(b.read32(&(), d + 0xa8), Ok(0x0fff_ffff));
    }
    // SVD derivedFrom TIM2 also covers the narrower TIM3 and TIM4.
    for t in [
        TIM2_BASE, TIM3_BASE, TIM4_BASE, TIM5_BASE, TIM6_BASE, TIM7_BASE,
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

#[test]
fn timer_and_serial_muxes_match_package() {
    use essiun_stm32l476::af::{SERIAL, TIMERS};
    let xml = include_str!("../../../third_party/stm32-open-pin-data/mcu/STM32L476R(C-E-G)Tx.xml");
    let doc = roxmltree::Document::parse(xml).unwrap();
    let mut signals = vec![];
    for pin in doc.descendants().filter(|n| n.has_tag_name("Pin")) {
        let pad = pin
            .attribute("Name")
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        for signal in pin.children().filter(|n| n.has_tag_name("Signal")) {
            let name = signal.attribute("Name").unwrap();
            if let Some((id, role)) = name.split_once('_')
                && (matches!(id, "TIM2" | "TIM3" | "TIM4" | "TIM5")
                    && matches!(role, "CH1" | "CH2" | "CH3" | "CH4")
                    || matches!(id, "USART1" | "USART2" | "USART3" | "LPUART1")
                        && matches!(role, "TX" | "RX"))
            {
                signals.push(format!("{pad} {name}"));
            }
        }
    }
    let mut mapped = vec![];
    for &(p, pin, _, id, ch) in TIMERS {
        mapped.push(format!(
            "P{}{pin} TIM{}_CH{}",
            p.letter(),
            id.index() + 2,
            ch + 1
        ));
    }
    for (id, p, tx, rx, _) in SERIAL {
        mapped.push(format!("P{}{tx} {}_TX", p.letter(), id.name()));
        mapped.push(format!("P{}{rx} {}_RX", p.letter(), id.name()));
    }
    mapped.sort();
    signals.sort();
    assert_eq!(mapped, signals);
}
