use roxmltree::Document;

// Both dies share interrupt positions, including SPI4 on packages without its pads.
pub fn check(
    doc: &Document<'_>,
    bases: &mut Vec<(u32, &str)>,
    spi: &[(u32, usize)],
    i2c: &[(u32, usize, usize)],
) {
    let check_irq = |name: &str, irq: usize| {
        assert!(
            doc.descendants()
                .filter(|n| n.has_tag_name("interrupt"))
                .any(|n| {
                    let field = |key: &str| {
                        n.children()
                            .find(|c| c.has_tag_name(key))
                            .and_then(|c| c.text())
                    };
                    field("name") == Some(name)
                        && field("value").and_then(|v| v.parse().ok()) == Some(irq)
                }),
            "{name} IRQ {irq}"
        );
    };
    let mut remove = |base, name: &str| {
        let pos = bases
            .iter()
            .position(|&(a, n)| a == base && n == name)
            .unwrap();
        bases.swap_remove(pos);
    };
    for (i, &(base, irq)) in spi.iter().enumerate() {
        let name = format!("SPI{}", i + 1);
        remove(base, &name);
        check_irq(&name, irq);
    }
    for (i, &(base, ev, er)) in i2c.iter().enumerate() {
        let name = format!("I2C{}", i + 1);
        remove(base, &name);
        check_irq(&format!("{name}_EV"), ev);
        check_irq(&format!("{name}_ER"), er);
    }
}
