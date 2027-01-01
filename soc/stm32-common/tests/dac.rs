use mimop_stm32_common::ip::dac::Dma;

// RM0433 §26.4.8. Requests are not queued, each underrun is separately W1C.
#[test]
fn dma_channels_do_not_share_acknowledgements() {
    let mut d = Dma::default();
    let cr = 0x30003000;
    for i in 0..2 {
        d.trigger(cr, i);
        assert!(d.request(i));
    }
    d.acknowledge(1);
    for i in 0..2 {
        d.trigger(cr, i);
    }
    assert_eq!(d.status(), 1 << 13);
    assert!(d.irq(cr));
    assert!(!d.request(0));
    assert!(d.request(1));
    d.clear(1 << 13);
    assert!(!d.irq(cr));
    d.configure(0);
    assert!(!d.request(1));
}
