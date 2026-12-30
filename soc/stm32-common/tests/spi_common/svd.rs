use mimop_core::time::Tick;
use mimop_stm32_common::ip::spi::{Controller, Generation, reg::*};
pub fn check<I: Generation>(chip: &str, count: u8, make: impl Fn(u8) -> Controller<I>) {
    let path = format!(
        "{}/../../third_party/cmsis-svd-stm32/stm32{}/STM32{chip}.svd",
        env!("CARGO_MANIFEST_DIR"),
        chip[..2].to_lowercase()
    );
    let xml = match std::fs::read_to_string(&path) {
        Ok(x) => x,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipping {path}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for index in 1..=count {
        let mut spi = make(index);
        let find = |name: &str| {
            doc.descendants()
                .find(|node| node.has_tag_name("peripheral") && child(*node, "name") == Some(name))
                .unwrap()
        };
        let mut peripheral = find(&format!("SPI{index}"));
        while let Some(base) = peripheral.attribute("derivedFrom") {
            peripheral = find(base);
        }
        // RM0390 implementation table and RM0008 §25.1 override shared
        // SPI layouts in the XML for SPI4 and medium-density F103.
        let absent = matches!(
            (chip, index),
            ("G071", 2) | ("F446", 4) | ("F103", _) | ("L476", _)
        );
        let mut checked = 0;
        for register in peripheral
            .descendants()
            .filter(|register| register.has_tag_name("register"))
        {
            let hex = |key| {
                u32::from_str_radix(child(register, key).unwrap().trim_start_matches("0x"), 16)
                    .unwrap()
            };
            let offset = hex("addressOffset");
            if offset > I2SPR {
                continue;
            }
            // G071 SPI2 inherits SPI1's XML even though only SPI1 has I2S.
            if absent && offset >= I2SCFGR {
                assert_eq!(spi.writable_mask(offset), 0);
                assert_eq!(spi.read(offset, Tick(0)), 0);
                continue;
            }
            // F1/F4 encode I2SDIV reset as an unprefixed binary string.
            let reset = if child(register, "resetValue") == Some("00000010") {
                2
            } else {
                hex("resetValue")
            };
            // RM0444 §34.7.2 and RM0351 §42.6.2 reset DS to 0111.
            let reset = if I::FIFO && offset == CR2 {
                assert_eq!(reset, 0);
                mimop_stm32_common::ip::spi_v2::bit::CR2_DS_8BIT
            } else {
                reset
            };
            let mut mask = 0;
            for field in register
                .descendants()
                .filter(|field| field.has_tag_name("field"))
            {
                if child(field, "access").or(child(register, "access")) == Some("read-only") {
                    continue;
                }
                let num = |key| child(field, key).unwrap().parse::<u32>().unwrap();
                mask |= ((1 << num("bitWidth")) - 1) << num("bitOffset");
            }
            assert_eq!(
                (spi.read(offset, Tick(0)), spi.writable_mask(offset)),
                (reset, mask),
                "{chip} SPI{index} {offset}"
            );
            checked += 1;
        }
        assert_eq!(checked, if absent { 7 } else { 9 });
    }
}

fn child<'a>(node: roxmltree::Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node.children()
        .find(|x| x.has_tag_name(tag))
        .and_then(|x| x.text())
}
