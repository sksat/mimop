#[path = "../../stm32f411/tests/support/spi_i2c_svd.rs"]
mod spi_i2c_svd;
use essiun_stm32f446::{
    dbgmcu::Dbgmcu, nvic, pwr::Pwr, rcc::Rcc, silicon_map::PERIPHERAL_BASES, tim::TimId,
};
use roxmltree::Node;

fn field<'a>(node: Node<'a, 'a>, key: &str) -> &'a str {
    node.children()
        .find(|n| n.has_tag_name(key))
        .and_then(|n| n.text())
        .unwrap_or("")
}
fn number(node: Node<'_, '_>, key: &str) -> u32 {
    let s = field(node, key).trim();
    s.strip_prefix("0x")
        .or_else(|| s.strip_prefix("0X"))
        .map_or_else(
            || s.parse().unwrap(),
            |s| u32::from_str_radix(s, 16).unwrap(),
        )
}
fn writable(reg: Node<'_, '_>) -> u32 {
    reg.descendants()
        .filter(|n| {
            n.has_tag_name("field")
                && field(*n, "access") != "read-only"
                && field(reg, "access") != "read-only"
        })
        .fold(0, |mask, f| {
            mask | (((1u64 << number(f, "bitWidth")) - 1) as u32) << number(f, "bitOffset")
        })
}

#[test]
fn die_map_and_registers() {
    let xml = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/cmsis-svd-stm32/stm32f4/STM32F446.svd"
    ))
    .unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    // RM0390 Table 1 includes backup SRAM, which has no SVD registers.
    let mut bases = vec![(0x4002_4000, "BKPSRAM")];
    let mut irqs = [0u32; 4];
    let mut rcc_offsets = Vec::new();
    for p in doc.descendants().filter(|n| n.has_tag_name("peripheral")) {
        let block = field(p, "name");
        bases.push((number(p, "baseAddress"), block));
        for i in p.children().filter(|n| n.has_tag_name("interrupt")) {
            let pos = number(i, "value") as usize;
            assert!(pos < nvic::IRQ_COUNT);
            irqs[pos / 32] |= 1 << (pos % 32);
        }
        for r in p.descendants().filter(|n| n.has_tag_name("register")) {
            let name = field(r, "name");
            let off = number(r, "addressOffset");
            if name == "OR" {
                let tim = match block {
                    "TIM2" => TimId::Two,
                    "TIM5" => TimId::Five,
                    "TIM11" => TimId::Eleven,
                    _ => continue,
                };
                assert_eq!(off, 0x50);
                assert_eq!(tim.capabilities().or, writable(r));
            }
            let (reset, mask) = match block {
                "RCC" => {
                    rcc_offsets.push(off);
                    (Rcc::new(None).read(off), Rcc::writable_mask(off))
                }
                "PWR" => (Pwr::new().read(off, false), Pwr::writable_mask(off)),
                "DBG" => (Dbgmcu::new().read(off), Dbgmcu::writable_mask(off)),
                _ => continue,
            };
            // RM0390 §6.3 and §33.6.1 override stale SVD resets.
            let svd_reset = number(r, "resetValue");
            let expected = match (block, name, svd_reset) {
                ("RCC", "AHB1ENR", 0x0010_0000) => 0,
                ("RCC", "AHB1LPENR", 0x7e67_91ff) => 0x6067_90ff,
                ("RCC", "AHB2LPENR", 0xf1) => 0x81,
                ("RCC", "AHB3LPENR", 1) => 3,
                ("RCC", "APB1LPENR", 0x36fe_c9ff) => 0x3fff_c9ff,
                ("RCC", "APB2LPENR", 0x0007_5f33) => 0x00c7_7f33,
                ("RCC", "PLLI2SCFGR", 0x2000_3000) => 0x2400_3010,
                ("RCC", "PLLSAICFGR", 0x2400_3000) => 0x0400_3010,
                ("DBG", "DBGMCU_IDCODE", 0x1000_6411) => 0x1000_6421,
                _ => svd_reset,
            };
            assert_eq!(reset, expected, "{block}.{name} reset");
            let bits = writable(r);
            let expected = match (block, name) {
                ("RCC", "CR") => bits | 1 << 28,        // PLLSAION
                ("RCC", "PLLCFGR") => bits | 7 << 28,   // PLLR
                ("RCC", "CFGR") => bits & !(1 << 23),   // I2S sources moved to DCKCFGR
                ("RCC", "APB1RSTR") => bits | 1 << 27,  // CECRST
                ("RCC", "CSR") => bits & !(0x7f << 25), // reset flags only clear via RMVF
                _ => bits,
            };
            assert_eq!(mask, expected, "{block}.{name} writable");
        }
    }
    use essiun_stm32f446::{
        chip::{F4Chip, Stm32f446},
        i2c::I2cId,
    };
    spi_i2c_svd::check(
        &doc,
        &mut bases,
        &Stm32f446::SPI
            .iter()
            .map(|id| (id.base(), id.irq()))
            .collect::<Vec<_>>(),
        &I2cId::ALL.map(|id| (id.base(), id.ev_irq(), id.er_irq())),
    );
    bases.sort_unstable();
    assert_eq!(bases, PERIPHERAL_BASES);
    // FPU IRQ 81 is present in RM0390 Table 38 only.
    assert_eq!(irqs[2] & (1 << 17), 0);
    irqs[2] |= 1 << 17;
    assert_eq!(irqs, nvic::IMPLEMENTED);
    rcc_offsets.sort_unstable();
    assert_eq!(
        rcc_offsets,
        (0..0x400)
            .step_by(4)
            .filter(|&off| Rcc::writable_mask(off) != 0)
            .collect::<Vec<_>>()
    );
}
