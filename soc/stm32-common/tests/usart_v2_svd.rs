use mimop_stm32_common::ip::usart_v2::{UsartV2, UsartV2Capabilities, UsartV2Instance, reg};
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum Id {
    Full,
    Basic,
    Lp,
}
impl UsartV2Instance for Id {
    fn capabilities(self) -> UsartV2Capabilities {
        match self {
            Self::Full => UsartV2Capabilities::FULL,
            Self::Basic => UsartV2Capabilities::BASIC,
            Self::Lp => UsartV2Capabilities::LP,
        }
    }
}
#[test]
fn reset_and_writable_masks_match_g071_svd() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    );
    let Ok(xml) = std::fs::read_to_string(path) else {
        eprintln!("skipping G071 SVD check: {path} missing");
        return;
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for (name, id) in [
        ("USART1", Id::Full),
        ("USART3", Id::Basic),
        ("LPUART", Id::Lp),
    ] {
        let p = doc
            .descendants()
            .find(|n| {
                n.has_tag_name("peripheral")
                    && n.children()
                        .any(|c| c.has_tag_name("name") && c.text() == Some(name))
            })
            .unwrap();
        let source = if p.attribute("derivedFrom").is_some() {
            doc.descendants()
                .find(|n| {
                    n.has_tag_name("peripheral")
                        && n.children()
                            .any(|c| c.has_tag_name("name") && c.text() == Some("USART1"))
                })
                .unwrap()
        } else {
            p
        };
        let u = UsartV2::new(id);
        for register in source.descendants().filter(|n| n.has_tag_name("register")) {
            let child = |tag| {
                register
                    .children()
                    .find(|c| c.has_tag_name(tag))
                    .and_then(|c| c.text())
            };
            let Some(offset) = child("addressOffset")
                .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            else {
                continue;
            };
            if offset > reg::PRESC {
                continue;
            }
            let reset = child("resetValue")
                .map(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).unwrap())
                .unwrap_or(0);
            if offset != reg::RDR {
                assert_eq!(
                    u.config(offset).unwrap_or(0),
                    reset,
                    "{name} {} reset",
                    child("name").unwrap()
                );
            }
            let mut svd_mask = 0;
            for f in register.descendants().filter(|n| n.has_tag_name("field")) {
                let fchild = |tag| {
                    f.children()
                        .find(|c| c.has_tag_name(tag))
                        .and_then(|c| c.text())
                        .and_then(|s| s.parse::<u32>().ok())
                };
                if let (Some(b), Some(w)) = (fchild("bitOffset"), fchild("bitWidth")) {
                    svd_mask |= ((1u32 << w) - 1) << b;
                }
            }
            let mask = u.writable_mask(offset);
            if id == Id::Basic {
                assert_eq!(mask & !svd_mask, 0, "BASIC subset of inherited SVD");
            } else if !matches!(offset, reg::ISR | reg::RDR) {
                assert_eq!(mask, svd_mask, "{name} {} mask", child("name").unwrap());
            }
        }
    }
}
