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

// RM0351 DAC_SR.BWST1 and DS10198 tTRIM. The two channels settle independently.
#[test]
fn buffer_and_sample_clock_boundaries() {
    use mimop::time::Tick;
    use mimop_stm32_common::ip::dac::Buffer;
    let mut b = Buffer::default();
    b.write(0, 0x40000001, 0, 4, Tick(7), 4_000_000);
    assert_eq!(b.deadline(), Some(Tick(207)));
    assert_eq!(b.read(52), 32768);
    b.sync(Tick(207), 0x40000001);
    assert_eq!(b.read(52), 0x40008000);
    assert_eq!(b.deadline(), Some(Tick(382)));
    b.sync(Tick(382), 0x40000001);
    assert_eq!(b.read(52), 0x40000000);
    assert_eq!(b.deadline(), None);
}
