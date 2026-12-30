use mimop_riscv::hazard3::{Hart, Hazard3Config, Priv};

#[test]
fn restored_hart_preserves_pmp_irq_and_effective_privilege() {
    let mut h = Hart::new(Hazard3Config::rp2350(1));
    h.set_pc(0x20000002);
    h.set_reg(31, 42);
    for (csr, value) in [
        (0x300, 1 << 17),
        (0x3b0, 0x2000_0007),
        (0x3a0, 0x9f),
        (0xbe0, 1 << 16),
        (0xbe3, 9 << 16),
    ] {
        assert!(h.csr_write_debug(csr, value));
    }
    h.set_irq(0, true);
    let mut restored: Hart = postcard::from_bytes(&postcard::to_allocvec(&h).unwrap()).unwrap();
    assert_eq!(restored.data_privilege(), Priv::User);
    assert_eq!(restored.pc(), h.pc());
    assert_eq!(restored.reg(31), 42);
    for csr in [0xf14, 0x300, 0x3b0, 0x3a0, 0xbe0, 0xbe3, 0x344] {
        assert_eq!(restored.csr_read_debug(csr), h.csr_read_debug(csr));
    }
    restored.set_irq(0, false);
    assert_eq!(restored.csr_read_debug(0x344), Some(0));
}
