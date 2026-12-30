use mimop_stm32_common::ip::{dma_channel::ChannelDma, dmamux::Dmamux};

#[test]
fn g071_dma_and_dmamux_svd_register_contract() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32g0/STM32G071.svd"
    );
    let Ok(xml) = std::fs::read_to_string(path) else {
        eprintln!("STM32G071.svd missing; skipping SVD conformance");
        return;
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    for peripheral in doc.descendants().filter(|n| n.has_tag_name("peripheral")) {
        let name = peripheral
            .children()
            .find(|n| n.has_tag_name("name"))
            .and_then(|n| n.text());
        if !matches!(name, Some("DMA1" | "DMAMUX")) {
            continue;
        }
        for register in peripheral
            .descendants()
            .filter(|n| n.has_tag_name("register"))
        {
            let child = |tag| {
                register
                    .children()
                    .find(|n| n.has_tag_name(tag))
                    .and_then(|n| n.text())
            };
            let Some(offset) = child("addressOffset")
                .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            else {
                continue;
            };
            let Some(reset) = child("resetValue")
                .and_then(|s| u32::from_str_radix(s.trim_start_matches("0x"), 16).ok())
            else {
                continue;
            };
            let reg_name = child("name").unwrap_or("");
            if name == Some("DMA1") {
                assert_eq!(ChannelDma::<7>::new().read(offset), reset, "{reg_name}");
                let writable = register
                    .descendants()
                    .filter(|n| {
                        n.has_tag_name("field")
                            && n.children()
                                .find(|c| c.has_tag_name("access"))
                                .and_then(|c| c.text())
                                != Some("read-only")
                    })
                    .fold(0u32, |mask, field| {
                        let get = |tag| {
                            field
                                .children()
                                .find(|n| n.has_tag_name(tag))
                                .and_then(|n| n.text())
                                .unwrap()
                                .parse::<u32>()
                                .unwrap()
                        };
                        mask | (((1u64 << get("bitWidth")) - 1) << get("bitOffset")) as u32
                    });
                assert_eq!(
                    ChannelDma::<7>::writable_mask(offset),
                    writable,
                    "{reg_name}"
                );
            } else if !reg_name.contains("SIDR")
                && !reg_name.contains("IPIDR")
                && !reg_name.contains("VERR")
                && !reg_name.contains("HWCFGR")
            {
                assert_eq!(Dmamux::<7, 4>::new().read(offset), reset, "{reg_name}");
                let writable = register
                    .descendants()
                    .filter(|n| n.has_tag_name("field"))
                    .fold(0u32, |mask, field| {
                        let get = |tag| {
                            field
                                .children()
                                .find(|n| n.has_tag_name(tag))
                                .and_then(|n| n.text())
                                .unwrap()
                                .parse::<u32>()
                                .unwrap()
                        };
                        mask | (((1u64 << get("bitWidth")) - 1) << get("bitOffset")) as u32
                    });
                let expected = if matches!(reg_name, "DMAMUX_CSR" | "DMAMUX_RGSR") {
                    0
                } else {
                    writable
                };
                assert_eq!(
                    Dmamux::<7, 4>::writable_mask(offset),
                    expected,
                    "{reg_name}"
                );
            }
        }
    }
}
