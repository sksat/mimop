use mimop_stm32f4::{f446::Stm32f446System as System, gpio::PortId};
#[path = "common/timer_dma.rs"]
mod timer_dma;

// RM0390 tables 28–29. Each selected request must debit one DMA beat.
#[test]
fn extra_timer_requests() {
    for (base, stream, channel, flag) in [
        (0x40001000, 1, 7, 1),
        (0x40001400, 2, 1, 1),
        (0x40001400, 4, 1, 1),
        (0x40010400, 1, 7, 1),
        (0x40010400, 2, 7, 2),
        (0x40010400, 3, 7, 4),
        (0x40010400, 4, 7, 8),
        (0x40010400, 2, 0, 2),
        (0x40010400, 2, 0, 4),
        (0x40010400, 2, 0, 8),
        (0x40010400, 7, 7, 16),
        (0x40010400, 7, 7, 32),
        (0x40010400, 7, 7, 64),
    ] {
        let mut s = System::new(None);
        s.bus_mut().load_flash(0, &[254, 231]);
        s.cpu_mut().set_pc(0x08000000);
        let dma = if base == 0x40010400 {
            0x40026410
        } else {
            0x40026010
        } + 24 * stream;
        for (a, v) in [
            (0x40023830, 3 << 21),
            (0x40023840, 48),
            (0x40023844, 2),
            (0x20000000, 42),
            (dma + 4, 1),
            (dma + 8, 0x20000010),
            (dma + 12, 0x20000000),
            (dma, channel << 25 | 0x5451),
            (base + 12, flag << 8),
            (base + 20, flag),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(mimop::time::Tick(1));
        assert_eq!(
            s.cpu_read32(0x20000010),
            Ok(42),
            "{base:x}/{stream}/{channel}/{flag} {:?}",
            s.halt_reason()
        );
    }
}
