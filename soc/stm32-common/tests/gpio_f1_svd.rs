use mimop_stm32_common::ip::gpio_f1::{
    GpioF1Port, GpioF1PortCapabilities, GpioF1PortInstance, reg::*,
};
use roxmltree::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct A;

impl GpioF1PortInstance for A {
    fn capabilities(self) -> GpioF1PortCapabilities {
        GpioF1PortCapabilities {
            crl: 0x4444_4444,
            crh: 0x4444_4444,
            pads: !0,
        }
    }
}

fn child_text<'a>(node: Node<'a, '_>, tag: &str) -> Option<&'a str> {
    node.children().find(|n| n.has_tag_name(tag))?.text()
}

fn value(node: Node<'_, '_>, tag: &str) -> u32 {
    let s = child_text(node, tag).unwrap();
    match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).unwrap(),
        None => s.parse().unwrap(),
    }
}

#[test]
fn gpioa_registers_match_stm32f103_svd() {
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
            eprintln!("Skipping GPIOA conformance check because {path} is missing");
            return;
        }
        Err(e) => panic!("Cannot read {path}: {e}"),
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let port = doc
        .descendants()
        .find(|n| n.has_tag_name("peripheral") && child_text(*n, "name") == Some("GPIOA"))
        .unwrap();
    let mut g = GpioF1Port::new(A);
    for (name, offset) in [
        ("CRL", CRL),
        ("CRH", CRH),
        ("IDR", IDR),
        ("ODR", ODR),
        ("BSRR", BSRR),
        ("BRR", BRR),
        ("LCKR", LCKR),
    ] {
        let reg = port
            .descendants()
            .find(|n| n.has_tag_name("register") && child_text(*n, "name") == Some(name))
            .unwrap();
        assert_eq!(offset, value(reg, "addressOffset"), "{name} offset");
        assert_eq!(g.read(offset), value(reg, "resetValue"), "{name} reset");
        let mut mask = 0;
        for field in reg.descendants().filter(|n| n.has_tag_name("field")) {
            if child_text(field, "access").or_else(|| child_text(reg, "access"))
                != Some("read-only")
            {
                mask |=
                    (((1u64 << value(field, "bitWidth")) - 1) as u32) << value(field, "bitOffset");
            }
        }
        assert_eq!(
            GpioF1Port::<A>::writable_mask(offset),
            mask,
            "{name} writable mask"
        );
    }
}
