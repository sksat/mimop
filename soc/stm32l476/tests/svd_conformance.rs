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
