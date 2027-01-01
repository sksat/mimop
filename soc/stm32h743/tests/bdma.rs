mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32h743::usart::UsartId::Lpuart1;
const D: u32 = 0x58025400;
const M: u32 = D + 1024;
const L: u32 = 0x58000c00;
const S: u32 = 0x38000000;
const B: u32 = 0x38800000;
fn enable(b: &mut Bus) {
    w(b, R + 0xe0, 1 << 21);
    w(b, R + 0xf4, 8);
}
fn start(b: &mut Bus, ch: u32, par: u32, mem: u32, count: u32, mode: u32) {
    let c = D + 8 + 20 * ch;
    w(b, c + 4, count);
    w(b, c + 8, par);
    w(b, c + 12, mem);
    w(b, c, mode | 1);
}
#[test]
fn gates_reset_and_copy() {
    for ch in 0..8 {
        let mut b = bus();
        w(&mut b, D + 12, 42);
        w(&mut b, M, 10);
        w(&mut b, L + 12, 1024);
        enable(&mut b);
        for a in [D + 12, M, L + 12] {
            assert_eq!(r(&mut b, a), 0);
        }
        w(&mut b, M, 10);
        w(&mut b, L + 12, 1024);
        w(&mut b, S, 0x12345678);
        start(&mut b, ch, S, B, 4, 0x40c6);
        assert_eq!(r(&mut b, B), 0x12345678);
        assert_eq!(r(&mut b, D), 7 << (ch * 4));
        let c = D + 8 + 20 * ch;
        assert_eq!(r(&mut b, c) & 1, 1);
        assert_eq!(r(&mut b, c + 4), 0);
        w(&mut b, S, 0xdeadbeef);
        w(&mut b, S + 4, 0xfeedface);
        w(&mut b, c + 4, 4);
        w(&mut b, M + 4 * ch, 10);
        assert_eq!(r(&mut b, c + 4), 0);
        assert_eq!(r(&mut b, B), 0x12345678);
        assert_eq!(r(&mut b, B + 4), 0);
        let irq = 129 + ch as usize;
        assert!(b.irq_line(irq));
        w(&mut b, D + 4, 2 << (ch * 4));
        assert!(b.irq_line(irq));
        w(&mut b, R + 0x88, 1 << 21);
        w(&mut b, R + 0x88, 0);
        w(&mut b, R + 0x9c, 8);
        w(&mut b, R + 0x9c, 0);
        assert!(!b.irq_line(irq));
        for a in [D, M, L + 12] {
            assert_eq!(r(&mut b, a), 0);
        }
        assert_eq!(b.take_unsupported(), None);
    }
}
#[test]
fn completed_rx_leaves_next_request_pending() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    enable(b);
    w(b, L + 12, 1024);
    w(b, L + 8, 64);
    w(b, L, 5);
    w(b, M, 9);
    start(b, 0, L + 36, S, 1, 0);
    assert!(s.inject_rx(Lpuart1, 0x41));
    assert_eq!(s.cpu_read32(D + 8), Ok(1));
    assert_eq!(s.cpu_read32(D + 12), Ok(0));
    assert!(s.inject_rx(Lpuart1, 0x42));
    assert_eq!(s.cpu_read32(D + 12), Ok(0));
    assert_eq!(s.peek(S, 1), Some(0x41));
    assert_eq!(s.cpu_read32(L + 36), Ok(0x42));
}

#[test]
fn d3_only() {
    for a in [
        0,
        0x8000000,
        0x20000000,
        0x24000000,
        0x30000000,
        U,
        0x52002000,
        S + 65536,
        B + 4096,
    ] {
        for (src, dst) in [(a, S), (S, a)] {
            let mut b = bus();
            enable(&mut b);
            start(&mut b, 0, src, dst, 1, 0x4008);
            assert_eq!(r(&mut b, D), 9);
            assert_eq!(r(&mut b, D + 8) & 1, 0);
            assert!(b.irq_line(129));
            assert_eq!(b.take_unsupported(), None);
        }
    }
}
#[test]
fn mux_errors() {
    for (id, name) in [(15, "SAI4"), (17, "ADC3 BDMA requires ADC3_DR")] {
        let mut b = bus();
        enable(&mut b);
        w(&mut b, M, id);
        assert_eq!(b.take_unsupported(), None);
        start(&mut b, 0, L + 36, S, 1, 0);
        halt(&mut b, name);
    }
}
#[test]
fn full_duplex_restore() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    enable(b);
    w(b, L + 12, 1033);
    w(b, L + 8, 192);
    w(b, L, 77);
    w(b, M, 9);
    w(b, M + 4, 10);
    w(b, D + 24, B);
    w(b, S + 8, 0x44434241);
    start(b, 0, L + 36, S, 2, 0x80a2);
    start(b, 1, L + 40, S + 8, 4, 0x92);
    assert!(s.inject_rx(Lpuart1, 1));
    for i in 2..=4 {
        assert!(s.push_rx(Lpuart1, i, Tick(60 * (i as u64 - 1))));
    }
    s.run_until(Tick(110));
    assert_eq!(s.cpu_read32(D + 8), Ok(0x180a3));
    let mut copy = program(&[0xe7fe]);
    copy.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(300));
    for _ in 110..300 {
        assert!(copy.step_one());
    }
    assert_eq!(s.snapshot(), copy.snapshot());
    assert_eq!(s.snapshot().scs.nvic_line[4], (1 << 14) | 6);
    assert_eq!(s.save_state().unwrap(), copy.save_state().unwrap());
    assert_eq!(s.peek(S, 2), Some(0x201));
    assert_eq!(s.peek(B, 2), Some(0x403));
    assert_eq!(s.cpu_read32(D + 8), Ok(0x80a3));
    assert_eq!(
        s.take_tx(Lpuart1)
            .iter()
            .map(|f| f.data as u8)
            .collect::<Vec<_>>(),
        b"ABCD"
    );
}

#[test]
fn d3_registers_and_controller_reset() {
    let mut b = bus();
    enable(&mut b);
    w(&mut b, S, 1024);
    start(&mut b, 0, S, L + 12, 1, 0x4a00);
    assert_eq!(r(&mut b, L + 12), 1024);
    w(&mut b, S, 1 << 21);
    start(&mut b, 1, S, R + 0x88, 1, 0x4a00);
    w(&mut b, R + 0x88, 0);
    assert_eq!(r(&mut b, D), 0);
}

#[test]
fn peripheral_request_with_d2_address_faults() {
    let mut b = bus();
    enable(&mut b);
    w(&mut b, L + 12, 1024);
    w(&mut b, L + 8, 128);
    w(&mut b, L, 9);
    w(&mut b, M, 10);
    start(&mut b, 0, U + 40, S, 1, 0x18);
    assert_eq!(r(&mut b, D), 9);
    assert!(b.irq_line(129));
}

#[test]
fn generated_transfer() {
    // RM0433 Tables 128–130. LPTIM2_OUT selects SIG_ID 10.
    let mut b = bus();
    enable(&mut b);
    w(&mut b, M, 1);
    w(&mut b, M + 256, 10 | 0x30000 | 3 << 19);
    w(&mut b, S, 0x41);
    start(&mut b, 0, S, S + 4, 4, 128);
    b.dmamux_edge(true, Some(8), Some(10), true);
    assert_eq!(r(&mut b, S + 4), 0x41414141);
}

#[test]
fn flash_outside_d3_signals_teif() {
    for (src, dst) in [(0x08000000, S), (S, 0x08000000)] {
        let mut b = bus();
        enable(&mut b);
        for (o, v) in [(4, 0x45670123), (4, 0xcdef89ab), (12, 0xb4)] {
            w(&mut b, F + o, v);
        }
        start(&mut b, 0, src, dst, 4, 0x40c6);
        assert_eq!(r(&mut b, D) & 8, 8);
        assert_eq!(b.take_unsupported(), None);
    }
}

// RM0433 §§16.4.6, 49.7. The bridge drives all 20 LPUART_BRR bits.
#[test]
fn bdma_apb4_write_widths() {
    for (mode, value, expected) in [(0, 0x35, 0x53535), (0x500, 0x4321, 0x14321)] {
        let mut b = bus();
        enable(&mut b);
        w(&mut b, S, value);
        start(&mut b, 0, S, L + 12, 1, 0x4000 | mode);
        assert_eq!(r(&mut b, L + 12), expected);
        assert_eq!(r(&mut b, D) & 0xa, 2);
    }
}

#[test]
fn generated_double_buffer_requires_circular_and_retargets_idle_bank() {
    // RM0433 §16.3.5 and BDMA_CCRx.DBM require CIRC, unlike DMA_SxCR.DBM.
    let mut b = bus();
    enable(&mut b);
    w(&mut b, M, 1);
    w(&mut b, M + 256, 10 | 0x30000);
    w(&mut b, D + 24, S + 8);
    start(&mut b, 0, S, S + 4, 1, 0x8000);
    halt(&mut b, "CIRC");
    start(&mut b, 0, S, S + 4, 1, 0x8020);
    for (n, address) in [S + 4, S + 8, S + 12].into_iter().enumerate() {
        w(&mut b, S, n as u32 + 1);
        b.dmamux_edge(true, Some(8), Some(10), true);
        assert_eq!(r(&mut b, address), n as u32 + 1);
        if n == 0 {
            w(&mut b, D + 20, S + 12);
        }
    }
}

#[test]
fn ct_without_double_buffer_selects_cm1() {
    // RM0433 §16.3.5, note following the double-buffer configuration steps.
    let mut b = bus();
    enable(&mut b);
    w(&mut b, S, 0x55);
    w(&mut b, D + 24, S + 8);
    start(&mut b, 0, S, S + 4, 1, 1 << 16 | 1 << 14);
    assert_eq!(r(&mut b, S + 4), 0);
    assert_eq!(r(&mut b, S + 8), 0x55);
}

#[test]
fn interrupt_edges_feed_generators() {
    // RM0433 Tables 129–130. Both edges of BDMA_CH0_IT drive channel 1.
    let mut b = bus();
    enable(&mut b);
    w(&mut b, S, 0xab);
    w(&mut b, M + 4, 1);
    w(&mut b, M + 256, 28 | 0x70000);
    start(&mut b, 1, S, S + 4, 2, 128);
    start(&mut b, 0, S, S + 8, 1, 0x4002);
    assert_eq!(r(&mut b, S + 4), 0xab);
    w(&mut b, D + 4, 15);
    assert_eq!(r(&mut b, S + 4), 0xabab);
}
