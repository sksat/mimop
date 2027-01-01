mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};
const M: u32 = 0x52000000;
const C: u32 = M + 64;
const A: u32 = 0x24000000;
const D: u32 = 0x20000000;
const S: u32 = 0x30000000;
const WORD: u32 = 0x400c0aaa;
const BLOCK: u32 = 1 << 28;
const GO: u32 = 0x10005;

fn setup(b: &mut Bus, base: u32, tcr: u32, n: u32, src: u32, dst: u32, port: u32) {
    w(b, R + 0xd4, 1);
    for (i, v) in [tcr, n, src, dst, 0, 0, port << 16].into_iter().enumerate() {
        w(b, base + 16 + i as u32 * 4, v)
    }
}

#[test]
fn buffer_flags_irq_and_reset() {
    let mut b = bus();
    w(&mut b, C + 16, 123);
    w(&mut b, R + 0xd4, 1);
    assert_eq!(r(&mut b, C + 16), 0);
    for i in [0, 15] {
        let c = C + 64 * i;
        setup(&mut b, c, WORD, 8, A, D, 2);
        w(&mut b, A, 0x11223344);
        w(&mut b, c + 12, GO);
        assert_eq!(r(&mut b, D), 0x11223344);
        assert_eq!(r(&mut b, c), 16);
        assert_eq!(r(&mut b, c + 20), 4);
        assert_eq!(r(&mut b, c + 12), 5);
        b.write8(&(), c + 14, 1).unwrap();
        assert_eq!(r(&mut b, c), 30);
        assert_eq!(r(&mut b, c + 12), 4);
        assert!(b.irq_line(122));
    }
    assert_eq!(r(&mut b, M), 0x8001);
    w(&mut b, C + 4, 2);
    assert_eq!(r(&mut b, M), 0x8000);
    assert!(b.irq_line(122));
    w(&mut b, R + 0xd4, 0);
    assert!(!b.irq_line(122));
    w(&mut b, R + 0xd4, 1);
    assert!(b.irq_line(122));
    w(&mut b, R + 0x7c, 1);
    w(&mut b, R + 0x7c, 0);
    assert_eq!(r(&mut b, M), 0);
    assert!(!b.irq_line(122));
}

#[test]
fn reserved_increment_modes_halt() {
    for (mode, field) in [(0b1001, "CxTCR.SINC"), (0b0110, "CxTCR.DINC")] {
        let mut b = bus();
        setup(&mut b, C, (WORD & !15) | mode | BLOCK, 4, A, S, 0);
        w(&mut b, C + 12, GO);
        halt(&mut b, field);
    }
}

#[test]
fn exchange_offset_and_packing() {
    let mut b = bus();
    w(&mut b, A, 0xaabbccdd);
    w(&mut b, A + 4, 0x11223344);
    for (t, ex, x, y) in [
        (WORD | 0x400, 0x2000, 0xccddaabb, 0),
        (WORD, 0x1000, 0xbbaaddcc, 0x22114433),
        (0x420c088a, 0, 0xaabbccdd, 0x11223344),
        (0x420c066a, 0, 0xaabbccdd, 0x11223344),
        (0x401c0ffa, 0x4000, 0x11223344, 0xaabbccdd),
    ] {
        setup(&mut b, C, t | BLOCK, 8, A, S, 0);
        w(&mut b, C + 12, GO | ex);
        assert_eq!(r(&mut b, S), x);
        assert_eq!(r(&mut b, S + 4), y);
        assert_eq!(r(&mut b, C), 30);
        w(&mut b, C + 4, 31);
    }
}

#[test]
fn repeated_with_signed_updates() {
    let mut b = bus();
    setup(
        &mut b,
        C,
        WORD | (2 << 28),
        4 | (1 << 20) | (1 << 18),
        D,
        A,
        1,
    );
    w(&mut b, D, 42);
    w(&mut b, C + 32, 0x40004);
    w(&mut b, C + 12, GO);
    assert_eq!(r(&mut b, A), 42);
    assert_eq!(r(&mut b, A + 8), 42);
    assert_eq!(r(&mut b, C + 20), 1 << 18);
}

#[test]
fn linked_resume() {
    for mode in [BLOCK, 3 << 28] {
        let mut s = program(&[0x6008, 0xe7fe]);
        let b = s.bus_mut();
        setup(b, C, WORD | mode, 4, A, D, 2);
        w(b, A, 123);
        w(b, C + 36, A + 64);
        for (i, v) in [WORD | mode, 4, D, S, 0, 0, 1 << 16, 0, 0, 0]
            .into_iter()
            .enumerate()
        {
            w(b, A + 64 + 4 * i as u32, v)
        }
        if mode == BLOCK {
            w(b, C + 12, GO);
            assert_eq!(r(b, C + 24), D);
            assert_eq!(r(b, S), 0);
        }
        s.cpu_mut().r[0] = GO;
        s.cpu_mut().r[1] = C + 12;
        let mut copy = program(&[0xe7fe]);
        copy.restore_state(&s.save_state().unwrap()).unwrap();
        s.run_until(Tick(20));
        for _ in 0..20 {
            assert!(copy.step_one());
        }
        assert_eq!(s.snapshot(), copy.snapshot());
        assert_eq!(s.save_state().unwrap(), copy.save_state().unwrap());
        assert_eq!(s.peek(S, 4), Some(123));
        assert_ne!(s.snapshot().scs.nvic_line[3] & (1 << 26), 0);
    }
}

#[test]
fn bus_faults_and_mask() {
    for (src, dst, p, esr) in [
        (D + 4, A, 0, 4),
        (A, D + 8, 0, 136),
        (A, S, 1, 0),
        (0xdead0000, S, 0, 0),
    ] {
        let mut b = bus();
        setup(&mut b, C, WORD | BLOCK, 4, src, dst, p);
        w(&mut b, C + 12, GO | 2);
        assert_eq!(r(&mut b, C) & 1, 1);
        assert_eq!(r(&mut b, C + 8), esr);
        assert_eq!(r(&mut b, C + 12) & 1, 0);
        assert!(b.irq_line(122));
        assert_eq!(b.take_unsupported(), None);
    }
    let mut b = bus();
    setup(&mut b, C, WORD | BLOCK, 4, A, S, 0);
    w(&mut b, C + 48, S + 8);
    w(&mut b, C + 12, GO);
    // RM0433 §14.5.5: software requests do not acknowledge via MAR.
    assert_eq!(b.take_unsupported(), None);
    assert_eq!(r(&mut b, S + 8), 0);
}

// Two SWRQ writes from one list become eligible together at channel release.
#[test]
fn priority() {
    for (pl, winner) in [(0, 2), (3, 1)] {
        let mut b = bus();
        for i in 1..=2 {
            setup(&mut b, C + 64 * i, WORD | BLOCK, 4, A + i * 4, S, 0);
            w(&mut b, A + i * 4, i);
        }
        w(&mut b, A + 16, GO);
        w(&mut b, A + 20, GO | (pl << 6));
        setup(&mut b, C, WORD | (3 << 28), 4, A + 16, C + 76, 0);
        w(&mut b, C + 36, A + 64);
        for (i, v) in [WORD | (3 << 28), 4, A + 20, C + 140, 0, 0, 0, 0, 0, 0]
            .into_iter()
            .enumerate()
        {
            w(&mut b, A + 64 + 4 * i as u32, v)
        }
        w(&mut b, C + 12, GO);
        assert_eq!(r(&mut b, S), winner);
    }
}

#[test]
fn error_status_and_clear() {
    for (t, n, src, dst, port, link, esr) in [
        (WORD, 4, A, S + 1, 0, 0, 0x480),
        (WORD, 2, A, S, 0, 0, 0x800),
        (0x421c088a, 2, A, S, 0, 0, 0x880),
        (0x401c0ffa, 8, D, S, 1, 0, 0x400),
        (WORD, 4, A, S, 0, 0xdead0040, 0x100),
    ] {
        let mut b = bus();
        setup(&mut b, C, t | BLOCK, n, src, dst, port);
        w(&mut b, C + 36, link);
        w(&mut b, C + 12, GO | 2);
        assert_eq!(r(&mut b, C + 8), esr);
        w(&mut b, C + 4, 1);
        assert_eq!(r(&mut b, C + 8), 0);
        assert!(!b.irq_line(122));
    }
}

#[test]
fn padding_truncation_and_decrement() {
    let mut b = bus();
    w(&mut b, A, 0x11223380);
    setup(&mut b, C, 0x5400088a, 2, A, S, 0);
    w(&mut b, C + 12, GO);
    assert_eq!(r(&mut b, S), 0xffffff80);
    assert_eq!(r(&mut b, S + 4), 0x33);
    setup(&mut b, C, 0x581c022b, 8, S + 4, A, 0);
    w(&mut b, C + 12, GO);
    assert_eq!(r(&mut b, A), 0x1122ff00);
    assert_eq!(r(&mut b, C + 28), A + 2);
}

#[test]
fn reachable_memories_and_mmio() {
    let mut b = bus();
    let mut src = A;
    w(&mut b, A, 0x1234);
    w(&mut b, R + 0xe0, 2);
    for dst in [
        0, 0x30020000, 0x30040000, 0x38000000, 0x38800000, 0x58020414, A,
    ] {
        setup(
            &mut b,
            C,
            WORD | BLOCK,
            4,
            src,
            dst,
            u32::from(src == 0) + 2 * u32::from(dst == 0),
        );
        w(&mut b, C + 12, GO);
        assert_eq!(r(&mut b, dst), 0x1234);
        src = dst;
    }
}

#[test]
fn second_buffer_fault_preserves_completed_progress() {
    let mut b = bus();
    setup(&mut b, C, WORD | BLOCK, 8, A, 0x2407fffc, 0);
    w(&mut b, C + 12, GO);
    assert_eq!(r(&mut b, C), 17);
    assert_eq!(r(&mut b, C + 20), 4);
    assert_eq!(r(&mut b, C + 24), A + 4);
}

#[test]
fn interrupt_masks_and_last_short_buffer() {
    let mut b = bus();
    setup(&mut b, C, WORD | (1 << 20), 12, A, S, 0);
    w(&mut b, C + 12, GO | 32);
    assert_eq!(r(&mut b, C + 20), 4);
    assert!(b.irq_line(122));
    w(&mut b, C + 4, 16);
    assert!(!b.irq_line(122));
    w(&mut b, C + 12, GO);
    for flag in [16, 8, 4, 2] {
        w(&mut b, C + 12, flag << 1);
        assert!(b.irq_line(122));
        w(&mut b, C + 4, flag);
        assert!(!b.irq_line(122));
    }
}

#[test]
fn software_descriptor_ignores_mask_and_diagnoses_unpaced_cycle() {
    for (next, mask, reason) in [(A + 64, 0, "CxLAR"), (0, S, "CxMAR")] {
        let mut b = bus();
        let t = WORD | (3 << 28);
        setup(&mut b, C, t, 4, A, S, 0);
        w(&mut b, C + 36, A + 64);
        for (i, v) in [t, 4, A, S, 0, next, 0, 0, mask, 123]
            .into_iter()
            .enumerate()
        {
            w(&mut b, A + 64 + 4 * i as u32, v)
        }
        w(&mut b, C + 12, GO);
        if mask != 0 {
            assert_eq!(b.take_unsupported(), None);
            assert_eq!(r(&mut b, S), 0);
            continue;
        }
        let msg = b.take_unsupported().unwrap();
        assert!(
            msg.contains("MDMA channel 0") && msg.contains(reason),
            "{msg}"
        );
        assert_eq!(r(&mut b, S), 0);
    }
}

#[test]
fn empty_block_and_link_alignment() {
    let mut b = bus();
    setup(&mut b, C, WORD | BLOCK, 0, A, S, 0);
    w(&mut b, C + 36, A + 7);
    assert_eq!(r(&mut b, C + 36), A);
    w(&mut b, C + 12, GO);
    assert_eq!(r(&mut b, C), 0);
    assert_eq!(r(&mut b, C + 12), 5);
}

#[test]
fn unpack_exchange_is_limited_to_each_destination_halfword() {
    let mut b = bus();
    setup(&mut b, C, 0x520c066a, 4, A, S, 0);
    w(&mut b, A, 0x11223344);
    w(&mut b, C + 12, GO | 0x3000);
    assert_eq!(r(&mut b, S), 0x22114433);
}

#[test]
fn higher_priority_request_runs_before_next_link() {
    let mut b = bus();
    setup(&mut b, C + 64, WORD | BLOCK, 4, A, S, 0);
    w(&mut b, A, 1);
    w(&mut b, A + 4, 2);
    w(&mut b, A + 8, GO | (3 << 6));
    let t = WORD | (3 << 28);
    setup(&mut b, C, t, 4, A + 8, C + 76, 0);
    w(&mut b, C + 36, A + 64);
    for (i, v) in [t, 4, A + 4, S, 0, 0, 0, 0, 0, 0].into_iter().enumerate() {
        w(&mut b, A + 64 + 4 * i as u32, v)
    }
    w(&mut b, C + 12, GO);
    assert_eq!(r(&mut b, S), 2);
}

#[test]
fn flash_master_restrictions() {
    for (src, dst) in [(A, 0x08000000), (0x08000000, A)] {
        let mut b = bus();
        for (o, v) in [(4, 0x45670123), (4, 0xcdef89ab), (12, 0xb4)] {
            w(&mut b, F + o, v);
        }
        setup(&mut b, C, WORD | BLOCK, 4, src, dst, 0);
        w(&mut b, C + 12, GO | 2);
        if dst == A {
            halt(&mut b, "FLASH");
        } else {
            assert_eq!(b.take_unsupported(), None);
            assert_ne!(r(&mut b, F + 16) & (1 << 18), 0);
        }
    }
}

// RM0433 §§2.1.3, 14.5, 49.7. Send one byte to the same APB4 port as BDMA.
#[test]
fn mdma_apb4_byte_write() {
    let mut b = bus();
    const BRR: u32 = 0x5800_0c0c;
    w(&mut b, R + 0xf4, 8);
    w(&mut b, A, 0x35);
    setup(&mut b, C, 0x4000_0000 | BLOCK, 1, A, BRR, 0);
    w(&mut b, C + 12, GO);
    assert_eq!(r(&mut b, BRR), 0x53535);
}

#[test]
fn dma_complete_ack_and_circular_descriptor() {
    // RM0433 Table 106, §§14.3.13, 14.5.13–14. The mask rearms DMA1 stream zero.
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    let t = (WORD | BLOCK) & !(1 << 30);
    setup(b, C, t, 4, S, D, 2);
    let link = A + 64;
    for (i, v) in [t, 4, S, D + 4, 0, link, 2 << 16, 0, 0x40020008, 0x3d]
        .into_iter()
        .enumerate()
    {
        w(b, link + 4 * i as u32, v);
    }
    w(b, C + 36, link);
    w(b, C + 48, 0x40020008);
    w(b, C + 52, 0x3d);
    w(b, C + 12, 5);
    w(b, R + 0xd8, 1);
    assert_eq!(r(b, C), 0);
    for (n, value) in [123, 456, 789].into_iter().enumerate() {
        let mut resumed = program(&[0xe7fe]);
        resumed.restore_state(&s.save_state().unwrap()).unwrap();
        let b = resumed.bus_mut();
        w(b, A, value);
        for (a, v) in [
            (0x40020014, 1),
            (0x40020018, A),
            (0x4002001c, S),
            (0x40020010, 0x5081),
        ] {
            w(b, a, v);
        }
        assert_eq!(r(b, D + if n == 0 { 0 } else { 4 }), value);
        assert_eq!(r(b, 0x40020000), 0);
        assert_eq!(r(b, C + 20), 4);
        assert_eq!(b.take_unsupported(), None);
        s = resumed;
    }
}

#[test]
fn hardware_mask_fault_reports_temd() {
    // RM0433 §14.5.4. A mask error is distinct from a data write fault.
    let mut b = bus();
    setup(&mut b, C, WORD & !(1 << 30), 4, A, S, 0);
    w(&mut b, C + 48, 0xdead0000);
    w(&mut b, C + 12, 3);
    b.mdma_request(0);
    assert_eq!(r(&mut b, C + 8), 1 << 9);
    assert!(b.irq_line(122));
}

#[test]
fn software_disable_signals_mdma_after_flush() {
    // RM0433 §15.3.16 and Table 106. A partial FIFO reaches SRAM before TCIF.
    let mut b = bus();
    setup(&mut b, C, (WORD | BLOCK) & !(1 << 30), 4, A + 4, D, 2);
    for (a, v) in [
        (C + 12, 1),
        (R + 0xd8, 1),
        (R + 0xe8, 1),
        (0x40020800, 22),
        (0x4000000c, 256),
        (A, 0x55),
        (0x40020014, 4),
        (0x40020018, A),
        (0x4002001c, A + 4),
        (0x40020024, 7),
        (0x40020010, 0x4001),
        (0x40000014, 1),
    ] {
        w(&mut b, a, v);
    }
    b.sync(Tick(1));
    assert_eq!(r(&mut b, D), 0);
    w(&mut b, 0x40020010, 0);
    assert_eq!(r(&mut b, D), 0x55);
}
