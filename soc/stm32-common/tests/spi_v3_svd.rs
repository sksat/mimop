use mimop::time::Tick;
use mimop_stm32_common::ip::spi_v3::{SpiV3, SpiV3Capabilities as Caps, reg::*};

fn child<'a>(node: roxmltree::Node<'a, '_>, key: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(key))?.text()
}

#[test]
fn h743_masks_and_resets() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32h7/STM32H743.svd"
    ))
    .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let find = |name: &str| {
        doc.descendants()
            .find(|p| p.has_tag_name("peripheral") && child(*p, "name") == Some(name))
            .unwrap()
    };
    for i in 1..=6 {
        let mut p = find(&format!("SPI{i}"));
        while let Some(base) = p.attribute("derivedFrom") {
            p = find(base);
        }
        let mut s = SpiV3::new(if i <= 3 { Caps::FULL } else { Caps::BASIC });
        let mut count = 0;
        for r in p.descendants().filter(|r| r.has_tag_name("register")) {
            let hex = |key| {
                u32::from_str_radix(child(r, key).unwrap().trim_start_matches("0x"), 16).unwrap()
            };
            let off = hex("addressOffset");
            let mut mask = 0;
            for f in r.descendants().filter(|f| f.has_tag_name("field")) {
                if child(f, "access").or(child(r, "access")) == Some("read-only") {
                    continue;
                }
                let n = |key| child(f, key).unwrap().parse::<u32>().unwrap();
                mask |= (!0u32 >> (32 - n("bitWidth"))) << n("bitOffset");
            }
            // SPI2..6 inherit SPI1. DS12110 omits I2S on SPI4..6.
            // HAL writes CSTART and packet enables. RM0433 §50.11.2 defines TSER.
            mask = match off {
                CR1 => mask | 0x10200, // RM0433 §50.11.1, IOLOCK and CSTART.
                IER => mask | 6,
                CR2 => mask | 0xffff0000,
                // RM0433 §§50.11.3, 50.11.10–13 override the inherited SPI1 fields.
                TXCRC | RXCRC => 0,
                CFG1 if i > 3 => mask & !((1 << 4) | (1 << 20)),
                CRCPOLY | UDRDR if i > 3 => mask & 0xffff,
                I2SCFGR if i > 3 => 0,
                _ => mask,
            };
            assert_eq!(
                (s.read(off, Tick(0)), s.writable_mask(off)),
                (hex("resetValue"), mask),
                "SPI{i} {off:#x}"
            );
            count += 1;
        }
        assert_eq!(count, 14);
    }
}
