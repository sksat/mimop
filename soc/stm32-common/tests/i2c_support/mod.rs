use mimop_stm32_common::ip::i2c_v2::{bit::*, reg::*};
pub fn check(part: &str, names: &[&str], mut model: impl FnMut(u32) -> (u32, u32)) {
    let path = format!(
        "{}/../../third_party/cmsis-svd-stm32/stm32{}/STM32{part}.svd",
        env!("CARGO_MANIFEST_DIR"),
        part[..2].to_lowercase()
    );
    let xml = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skipping missing {path}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    fn get<'a>(node: roxmltree::Node<'a, '_>, tag: &str) -> Option<&'a str> {
        node.children().find(|c| c.has_tag_name(tag))?.text()
    }
    let peripheral = |name: &str| {
        doc.descendants()
            .find(|node| node.has_tag_name("peripheral") && get(*node, "name") == Some(name))
            .unwrap()
    };
    for &name in names {
        let instance = peripheral(name);
        let source = instance
            .attribute("derivedFrom")
            .map_or(instance, peripheral);
        let mut count = 0;
        for register in source
            .descendants()
            .filter(|node| node.has_tag_name("register"))
        {
            count += 1;
            let hex = |tag| {
                u32::from_str_radix(
                    get(register, tag).unwrap_or("0").trim_start_matches("0x"),
                    16,
                )
                .unwrap()
            };
            let offset = hex("addressOffset");
            let mut mask = 0;
            for field in register
                .descendants()
                .filter(|node| node.has_tag_name("field"))
            {
                if get(field, "access").or(get(register, "access")) != Some("read-only") {
                    let num = |tag| get(field, tag).unwrap().parse::<u32>().unwrap();
                    mask |= ((1u32 << num("bitWidth")) - 1) << num("bitOffset");
                }
            }
            let (reset, writable) = model(offset);
            assert_eq!(reset, hex("resetValue"), "{part} {name} {offset:#x}");
            let difference = match (name, offset) {
                ("FMPI2C", CR1) => CR1_WUPEN,
                ("FMPI2C", ISR) => ISR_TXE | ISR_TXIS,
                ("FMPI2C", TXDR) => TXDR_WRITABLE,
                _ => 0,
            };
            assert_eq!(mask ^ writable, difference, "{part} {name} {offset:#x}");
        }
        assert!(count >= 9);
    }
}
