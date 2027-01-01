mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::usart::UsartId;
const D: u32 = 0x40020000;
const M: u32 = D + 0x800;
const FMC: u32 = 0x52004000;
const AXI: u32 = 0x24000000;

fn start(b: &mut Bus, cr: u32, src: u32, dst: u32, n: u32, mode: u32) {
    w(b, cr + 4, n);
    w(b, cr + 8, src);
    w(b, cr + 12, dst);
    w(b, cr, mode | 1);
}

#[test]
fn streams() {
    for (i, irq) in [
        11, 12, 13, 14, 15, 16, 17, 47, 56, 57, 58, 59, 60, 68, 69, 70,
    ]
    .into_iter()
    .enumerate()
    {
        let mut b = bus();
        let d = D + (i as u32 / 8) * 1024;
        let cr = d + 16 + i as u32 % 8 * 24;
        w(&mut b, cr, 0x400);
        w(&mut b, R + 0xd8, 3);
        assert_eq!(r(&mut b, cr), 0);
        w(&mut b, cr, 7 << 25);
        assert_eq!(r(&mut b, cr), 0);
        let dst = [AXI, 0x30000000, 0x30020000, 0x30040000, 0x38000000][i % 5];
        b.load_flash(0, &[1, 2, 3, 4]);
        start(&mut b, cr, 0x08000000, dst, 4, 0x690);
        assert_eq!(r(&mut b, dst), 0x04030201);
        assert!(b.irq_line(irq));
        assert_eq!(r(&mut b, cr) & 1, 0);
        w(&mut b, d + 8 + (i as u32 / 4 % 2) * 4, u32::MAX);
        assert!(!b.irq_line(irq));
        w(&mut b, R + 0x80, 1 << (i / 8));
        w(&mut b, R + 0x80, 0);
        assert_eq!(r(&mut b, cr), 0);
        assert_eq!(b.take_unsupported(), None);
    }
}

#[test]
fn tcm_error() {
    for tcm in [0, 0x20000000] {
        for (src, dst) in [(tcm, AXI), (AXI, tcm)] {
            let mut b = bus();
            w(&mut b, R + 0xd8, 1);
            start(&mut b, D + 16, src, dst, 1, 0x84);
            assert_eq!(r(&mut b, D), 8);
            assert_eq!(r(&mut b, D + 16) & 1, 0);
            assert!(b.irq_line(11));
            assert_eq!(b.take_unsupported(), None);
        }
    }
}

#[test]
fn mux_rx_restore() {
    let mut s = program(&[0xbf30, 0xe7fd]);
    serial(&mut s, 13);
    let b = s.bus_mut();
    w(b, R + 0xd8, 2);
    w(b, R + 0xd4, 4096);
    w(b, FMC, 0x30d2);
    w(b, M + 60, 45);
    w(b, U + 8, 64);
    start(b, D + 0x4b8, U + 36, AXI, 2, 0x410);
    assert!(s.inject_rx(UsartId::Usart3, 65));
    assert_eq!(s.peek(AXI, 1), Some(65));
    assert!(s.push_rx(UsartId::Usart3, 66, Tick(2000)));
    let mut copy = program(&[0xbf30, 0xe7fd]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    assert_eq!(s.snapshot(), copy.snapshot());
    for sys in [&mut s, &mut copy] {
        sys.run_until(Tick(4000));
        assert_eq!(sys.peek(AXI, 2), Some(0x4241));
        assert!(sys.bus().irq_line(70));
        assert_eq!(sys.cpu_read32(FMC), Ok(0x30d2));
    }
    assert_eq!(copy.save_state().unwrap(), s.save_state().unwrap());
}

#[test]
fn mux_routes() {
    for (i, rx) in [41, 43, 45, 63, 65, 71, 79, 81].into_iter().enumerate() {
        for dir in 0..2 {
            let mut b = bus();
            w(&mut b, R + 0xd8, 1);
            w(&mut b, M, rx + dir);
            start(
                &mut b,
                D + 16,
                UsartId::ALL[i].base() + 36 + 4 * dir,
                AXI,
                1,
                dir << 6,
            );
            assert_eq!(b.take_unsupported(), None);
            assert_eq!(r(&mut b, D + 16) & 1, 1);
        }
    }
    let mut b = bus();
    w(&mut b, R + 0xd8, 1);
    w(&mut b, M, 46);
    start(&mut b, D + 16, U + 4, AXI, 1, 64);
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn bank_enable() {
    let mut b = bus();
    assert_eq!(r(&mut b, FMC), 0);
    w(&mut b, R + 0xd4, 4096);
    assert_eq!(r(&mut b, FMC), 0x30db);
    w(&mut b, FMC, 0x30db);
    w(&mut b, FMC, 0x30d2);
    assert_eq!(b.take_unsupported(), None);
    for (o, v) in [(0, 1), (8, 1), (16, 1), (24, 1), (0, 1 << 31), (0x80, 4)] {
        w(&mut b, FMC + o, v);
        halt(&mut b, "FMC");
    }
    w(&mut b, R + 0x7c, 4096);
    w(&mut b, R + 0x7c, 0);
    assert_eq!(r(&mut b, FMC), 0x30db);
}

#[test]
fn rng_polling() {
    let mut b = bus();
    let a = 0x48021800;
    w(&mut b, R + 0xdc, 64);
    w(&mut b, a, 4);
    assert_eq!(r(&mut b, a + 4), 1);
    assert_ne!(r(&mut b, a + 8), r(&mut b, a + 8));
    w(&mut b, R + 0x84, 64);
    w(&mut b, R + 0x84, 0);
    assert_eq!(r(&mut b, a + 4), 0);
}

#[test]
fn staged_and_external() {
    use mimop::board::MmioPolicy;
    for a in [0x60000000, 0x70000000, 0x80000000, 0xc0000000, 0xd0000000] {
        let mut s = program(&[0x6008, 0x2401]);
        s.set_mmio_policy(MmioPolicy::Lenient);
        s.cpu_mut().r[0] = 1 << 16;
        s.cpu_mut().r[1] = a;
        s.cpu_write32(R + 0xe0, 1 << 21).unwrap();
        assert!(!s.step_one(), "{a:x}");
        assert!(s.halt_reason().unwrap().contains("FMC"));
    }
}

#[test]
fn trigger_and_commutation_requests_wait_for_event() {
    for id in [16, 17, 28, 52, 53, 60, 107, 108] {
        let mut b = bus();
        w(&mut b, R + 0xd8, 1);
        w(&mut b, M, id);
        start(&mut b, D + 16, 0x40000034, AXI, 1, 64);
        assert_eq!(b.take_unsupported(), None);
        assert_eq!(r(&mut b, D + 20), 1);
    }
}

#[test]
fn tx_gate_and_bulk_advance() {
    let mut b = bus();
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 100);
    w(&mut b, U, 9);
    w(&mut b, R + 0xd8, 1);
    w(&mut b, M, 46);
    w(&mut b, AXI, 0x44332211);
    start(&mut b, D + 16, U + 40, AXI, 4, 0x450);
    assert_eq!(r(&mut b, D + 20), 4);
    w(&mut b, R + 0xd8, 0);
    w(&mut b, U + 8, 128);
    b.sync(Tick(2000));
    assert!(b.usart_mut(UsartId::Usart3).take_tx().is_empty());
    w(&mut b, R + 0xd8, 1);
    b.sync(Tick(8000));
    assert_eq!(
        b.usart_mut(UsartId::Usart3)
            .take_tx()
            .iter()
            .map(|f| (f.data, f.end.0))
            .collect::<Vec<_>>(),
        [(17, 3000), (34, 4000), (51, 5000), (68, 6000)]
    );
    assert!(b.irq_line(11));
    assert_eq!(b.take_unsupported(), None);
}

#[test]
fn dma_external_access_is_unsupported() {
    let mut b = bus();
    w(&mut b, R + 0xd8, 3);
    start(&mut b, D + 16, AXI, 0x60000000, 1, 0x84);
    halt(&mut b, "FMC");
}

#[test]
fn mux_pass_through_and_reset() {
    let mut b = bus();
    w(&mut b, R + 0xd8, 3);
    for i in 0..16 {
        w(&mut b, M + 4 * i, 41 + i);
        b.write8(&(), M + 4 * i + 1, 1).unwrap();
        assert_eq!(r(&mut b, M + 4 * i), 0x100 + 41 + i);
    }
    assert_eq!(r(&mut b, M + 128), 0);
    assert!(!b.irq_line(102));
    w(&mut b, R + 0x80, 1);
    w(&mut b, M, 42);
    w(&mut b, R + 0x80, 0);
    assert_eq!(r(&mut b, M), 0);
    assert_eq!(r(&mut b, M + 32), 0x100 + 49);
}

#[test]
fn dmamux1_id_widths() {
    let mut b = bus();
    w(&mut b, R + 0xd8, 3);
    w(&mut b, M, 0x1f00_00ff);
    w(&mut b, M + 0x100, 0x1f);
    assert_eq!(r(&mut b, M), 0x0700_007f);
    assert_eq!(r(&mut b, M + 0x100), 7);
}

#[test]
fn lisr_poll_ends_at_usart_tx_dma_completion() {
    use mimop::bus::AccessWidth::Word;
    use mimop_cortex_m::v7m::bus::PollBus;
    let mut b = bus();
    w(&mut b, R + 0xe8, 1 << 18);
    w(&mut b, U + 12, 100);
    w(&mut b, U, 9);
    w(&mut b, U + 8, 128);
    w(&mut b, R + 0xd8, 1);
    w(&mut b, M, 46);
    start(&mut b, D + 16, U + 40, AXI, 2, 0x450);
    assert_eq!(r(&mut b, D + 20), 1);
    let before = r(&mut b, D);
    assert_eq!(before & 32, 0);
    assert_eq!(b.poll_value(D, Word, Tick(0)), Some((before, Tick(1000))));
    b.sync(Tick(999));
    assert_eq!(r(&mut b, D), before);
    b.sync(Tick(1000));
    assert_eq!(r(&mut b, D + 20), 0);
    assert_ne!(r(&mut b, D) & 32, 0);
}

#[test]
fn generated_request_and_overrun() {
    // RM0433 Tables 124–127 and §17.4.5. EXTI0 clocks generator zero.
    let mut b = bus();
    w(&mut b, R + 0xd8, 1);
    w(&mut b, M, 1);
    w(&mut b, M + 256, 6 | 0x30100 | 1 << 19);
    w(&mut b, AXI, 0x55);
    start(&mut b, D + 16, AXI, AXI + 4, 2, 1 << 10);
    b.dmamux_edge(false, Some(6), Some(6), true);
    assert_eq!(r(&mut b, AXI + 4), 0x5555);
    for _ in 0..2 {
        b.dmamux_edge(false, Some(6), Some(6), true);
    }
    assert!(b.irq_line(102));
    w(&mut b, M + 0x144, 1);
    assert!(!b.irq_line(102));
}

#[test]
fn lptim1_drives_generator_without_output_pin() {
    // RM0433 Table 126, §§17.4.5 and 43. LPTIM1_OUT clocks generator zero.
    let mut s = program(&[0xe7fe]);
    let t = 0x40002400;
    let b = s.bus_mut();
    w(b, R + 0xd8, 1);
    w(b, R + 0xe8, 1 << 9);
    w(b, M, 1);
    w(b, M + 256, 3 | 0x30000);
    w(b, AXI, 0x42);
    start(b, D + 16, AXI, AXI + 4, 2, 1 << 10);
    for (a, v) in [(t + 16, 1), (t + 24, 20), (t + 20, 8), (t + 16, 5)] {
        w(b, a, v);
    }
    s.run_until(Tick(65));
    assert_eq!(s.cpu_read32(AXI + 4), Ok(0x4242));
}
