use mimop_stm32_common::ip::dma_cselr::OFFSET;
#[test]
fn channel_layout() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32l4/STM32L476.svd"
    );
    let xml = match std::fs::read_to_string(path) {
        Ok(xml) => xml,
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && std::env::var("MIMOP_REQUIRE_SVD").as_deref() != Ok("1") =>
        {
            return;
        }
        Err(e) => panic!("{path}: {e}"),
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let field = |n: roxmltree::Node<'_, '_>, key: &str| {
        n.children()
            .find(|x| x.has_tag_name(key))
            .unwrap()
            .text()
            .unwrap()
            .to_owned()
    };
    let mut count = 0;
    for r in doc
        .descendants()
        .filter(|n| n.has_tag_name("register") && field(*n, "name") == "CSELR")
    {
        count += 1;
        assert_eq!(
            u32::from_str_radix(field(r, "addressOffset").trim_start_matches("0x"), 16).unwrap(),
            OFFSET
        );
        let mut offsets = vec![];
        for f in r.descendants().filter(|n| n.has_tag_name("field")) {
            assert_eq!(field(f, "bitWidth"), "4");
            offsets.push(field(f, "bitOffset").parse::<usize>().unwrap());
        }
        offsets.sort();
        assert_eq!(offsets, [0, 4, 8, 12, 16, 20, 24]);
    }
    assert!(count > 0);
}
