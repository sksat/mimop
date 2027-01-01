use mimop_stm32_common::ip::dmamux::{Dmamux, reg};

#[test]
fn event_enable_preserves_request_routing() {
    // RM0444 DMAMUX_CxCR.EGE emits a sideband event; it does not gate DMA requests.
    let mut mux = Dmamux::<7, 4>::new();
    assert_eq!(mux.write(4, 51 | (1 << 9), u32::MAX), None);
    assert_eq!(mux.selected_request(1), Some(51));
}
#[test]
fn selection_reset_masks_and_enable() {
    let mut m = Dmamux::<7, 4>::new();
    assert_eq!(m.read(0), 0);
    assert_eq!(m.selected_request(0), None);
    assert_eq!(Dmamux::<7, 4>::writable_mask(0), 0x1fff_03ff);
    assert_eq!(m.write(0, 42, u32::MAX), None);
    assert_eq!(m.selected_request(0), Some(42));
    assert_eq!(m.write(4, 1 << 16, u32::MAX), None);
    assert_eq!(m.write(8, 1 << 9, u32::MAX), None);
    assert_eq!(m.write(reg::RG_BASE, 1 << 16, u32::MAX), None);
    assert_eq!(m.read(reg::CSR), 0);
    assert_eq!(m.read(reg::RGSR), 0);
}

#[test]
fn sync_quota_event_chain_and_both_overruns() {
    // RM0433 §§17.3–17.6, RM0444 DMAMUX request generator and synchronization.
    let mut m = Dmamux::<16, 8>::new();
    m.write(0, 9 | 0x300 | 1 << 16 | 1 << 17 | 1 << 19 | 6 << 24, !0);
    m.write(reg::RG_BASE, 0x100 | 1 << 16 | 1 << 17 | 2 << 19, !0);
    assert!(!m.open(0));
    m.edge(Some(6), Some(6), true);
    assert!(m.open(0));
    m.edge(Some(6), Some(6), true);
    assert!(m.irq());
    assert_eq!(m.read(reg::CSR), 1);
    m.write(reg::CFR, 1, !0);
    assert!(!m.irq());
    m.acknowledge(0);
    assert!(!m.generated(1));
    m.acknowledge(0);
    assert!(!m.open(0));
    assert!(m.generated(1));
    m.edge(None, Some(0), true);
    assert_eq!(m.read(reg::RGSR), 1);
    m.write(reg::RGCFR, 1, !0);
    assert!(!m.irq());
    m.write(4, 1, !0);
    for _ in 0..3 {
        assert!(m.generated(1));
        m.acknowledge(1);
    }
    assert!(!m.generated(1));
}
