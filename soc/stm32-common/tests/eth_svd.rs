use mimop_core::time::Tick;
use mimop_stm32_common::ip::eth::{Eth, reg::*};
fn child<'a>(n: roxmltree::Node<'a, '_>, key: &str) -> Option<&'a str> {
    n.children().find(|c| c.has_tag_name(key))?.text()
}

#[test]
fn h743_masks_and_resets() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32h7/STM32H743.svd"
    ))
    .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut eth = Eth::new(1, 1, true);
    let mut seen = std::collections::BTreeSet::new();
    let hex =
        |n, k| u32::from_str_radix(child(n, k).unwrap().trim_start_matches("0x"), 16).unwrap();
    for p in doc.descendants().filter(|n| {
        n.has_tag_name("peripheral")
            && child(*n, "name").is_some_and(|s| s.starts_with("Ethernet_"))
    }) {
        for r in p.descendants().filter(|n| n.has_tag_name("register")) {
            let off = hex(p, "baseAddress") - 0x40028000 + hex(r, "addressOffset");
            // RM0433 §58.11.4 pp.2980–2990. The SVD omits HWF0/3 and misplaces MACARPAR.
            if (0x900..0xc00).contains(&off)
                || matches!(
                    off,
                    0xc4 | 0xd4 | 0xd8 | 0x74c | 0x750 | 0x798 | 0x7ec..=0x7f8
                )
            {
                continue;
            }
            let mut mask = 0;
            for f in r.descendants().filter(|f| f.has_tag_name("field")) {
                if child(f, "access").or(child(r, "access")) == Some("read-only") {
                    continue;
                }
                let n = |k| child(f, k).unwrap().parse::<u32>().unwrap();
                mask |= (!0u32 >> (32 - n("bitWidth"))) << n("bitOffset");
            }
            // RM0433 §58.11.2–4 pp.2918–2997. Missing fields, reserved flow control and read-only RWKPTR.
            mask = match off {
                DMACRXCR => mask & !6,
                DMAMR => 0x37803,
                DMASBMR => 0x5001,
                DMACRXRLR => 0xff03ff,
                DMACRXIWTR => 0x300ff,
                MTLRXQOMR => 0x7b,
                MACPCSR => 0x80000607,
                MACLCSR => 0x003b0000,
                MMC_RX_INTERRUPT_MASK | MMC_TX_INTERRUPT_MASK => mask | 1 << 27,
                _ => mask,
            };
            let reset = match off {
                DMASBMR => 0,
                MACCR => 0x8000,
                MAC1USTCR => 99,
                MACVR => 0x3142,
                MACHWF1R => 0x11041904,
                _ => hex(r, "resetValue"),
            };
            assert!(seen.insert(off));
            assert_eq!(
                (eth.read(off, !0, Tick(0)), Eth::writable_mask(off)),
                (reset, mask),
                "{off:x}"
            );
        }
    }
    // RM0433 §58.11.4 p.3013. MACTSCR retains its reset value until timestamping is supported.
    for (off, reset) in [(0x11c, 0x0a0d73f5), (0x128, 32), (0xb00, 0x2000)] {
        seen.insert(off);
        assert_eq!(eth.read(off, !0, Tick(0)), reset);
        assert_eq!(Eth::writable_mask(off), 0);
    }
    for off in 0..0x1200 {
        assert_eq!(Eth::implemented(off), seen.contains(&off), "{off:x}");
    }
}
