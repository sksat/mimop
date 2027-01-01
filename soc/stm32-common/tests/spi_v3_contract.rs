use mimop::{state::RestoreState, time::Tick};
use mimop_stm32_common::ip::spi_v3::{SpiBus, SpiV3, SpiV3Capabilities as Caps, bit::*, reg::*};
#[derive(Default)]
struct Trace(Vec<(u16, u8)>);
impl SpiBus for Trace {
    fn exchange(&mut self, w: u16, b: u8) -> u16 {
        self.0.push((w, b));
        w
    }
}
const ON: u32 = CR1_SPE | CR1_SSI;
const GO: u32 = ON | CR1_CSTART;
fn setup(c: Caps, cfg: u32, mode: u32, size: u32) -> SpiV3 {
    let mut s = SpiV3::new(c);
    for (r, v) in [
        (CFG1, cfg),
        (CR1, CR1_SSI),
        (CFG2, CFG2_MASTER | mode),
        (CR2, size),
        (CR1, ON),
    ] {
        s.write(r, v, !0, Tick(0));
    }
    s
}
fn sr(s: &SpiV3) -> u32 {
    s.peek(SR).unwrap()
}

#[test]
fn hal_send_read_and_blocking_transfer_or_write() {
    for framed in [false, true] {
        let mut s = setup(
            Caps::FULL,
            7,
            if framed { CFG2_SSOE } else { CFG2_SSM },
            framed as u32,
        );
        let mut p = Trace::default();
        let mut t = Tick(0);
        for len in [1, 3, 9] {
            if framed {
                s.write(CR1, ON | CR1_CSUSP, !0, t);
                assert_eq!(sr(&s) & SR_EOT, 0);
                s.write(CR1, CR1_SSI, !0, t);
                s.write(CR2, len, !0, t);
                s.write(CR1, ON, !0, t);
            }
            for i in 0..len.min(4) {
                assert_ne!(sr(&s) & SR_TXP, 0);
                s.write(TXDR, i, 255, t);
                s.write(CR1, GO, !0, t);
            }
            for i in 0..len {
                t = s.next_event().unwrap();
                s.sync(t, &mut p);
                if i + 4 < len {
                    assert_ne!(sr(&s) & SR_DXP, 0);
                    s.write(TXDR, i + 4, 255, t);
                }
                assert_ne!(sr(&s) & SR_RXP, 0);
                assert_eq!(s.read_lanes(RXDR, 255, t), i);
            }
            assert_ne!(sr(&s) & SR_TXC, 0);
            if framed {
                assert_ne!(sr(&s) & SR_EOT, 0);
                s.write(CR1, ON | CR1_CSUSP, !0, t);
                assert_eq!(s.read(CR1, t) & CR1_CSTART, 0);
                s.write(IFCR, SR_EOT | SR_TXTF, !0, t);
                assert_eq!(sr(&s) & (SR_TXC | SR_EOT | SR_TXTF), 0);
            } else {
                assert_ne!(s.read(CR1, t) & CR1_CSTART, 0);
                assert_eq!(sr(&s) & (SR_EOT | SR_TXTF), 0);
            }
        }
    }
}

#[test]
fn packed_size_irq_dma_and_tail() {
    let mut s = setup(
        Caps::FULL,
        7 | (2 << 5) | CFG1_TXDMAEN | CFG1_RXDMAEN,
        CFG2_SSM,
        5,
    );
    let mut p = Trace::default();
    assert!(s.tx_dma_request());
    s.write(IER, 6, !0, Tick(0));
    assert!(s.irq_line());
    s.write(TXDR, 0x04030201, !0, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    assert_eq!(sr(&s) >> 16, 5);
    assert_eq!(sr(&s) & SR_TXTF, 0);
    s.write(TXDR, 5 << 24, 0xff000000, Tick(0));
    assert_eq!(s.peek(IER), Some(0));
    assert!(!s.tx_dma_request());
    assert_eq!(sr(&s) & (SR_TXP | SR_TXTF | SR_EOT | SR_TXC), SR_TXTF);
    s.write(IER, 16, !0, Tick(0));
    assert!(s.irq_line());
    s.sync(Tick(48), &mut p);
    assert_eq!(sr(&s) >> 16, 2);
    assert!(s.rx_dma_request());
    assert_eq!(s.read_lanes(RXDR, 0xffff0000, Tick(48)), 0x02010000);
    s.sync(Tick(79), &mut p);
    assert!(!s.rx_dma_request());
    assert_eq!(sr(&s) >> 16, 1);
    assert_eq!(s.read_lanes(RXDR, 0xff00, Tick(79)), 0x300);
    s.write(IER, 8, !0, Tick(79));
    assert!(!s.irq_line());
    s.sync(Tick(80), &mut p);
    assert!(s.irq_line() && s.rx_dma_request());
    assert_eq!(sr(&s), SR_TXTF | SR_EOT | SR_TXC | (2 << 13));
    assert_eq!(s.peek(CR1), Some(ON));
    assert_eq!(s.peek(RXDR), None);
    assert_eq!(s.read(RXDR, Tick(80)), 0x504);
    assert!(!s.rx_dma_request());
}

#[test]
fn wire_order_widths_and_delays() {
    for (bits, br, lsb, ss) in [
        (4, 0, false, false),
        (12, 3, true, true),
        (17, 1, true, false),
        (24, 2, false, true),
        (32, 7, true, true),
    ] {
        let mut s = setup(
            Caps::FULL,
            (bits - 1) | (br << 28),
            0x35 | if ss { CFG2_SSOE } else { CFG2_SSM } | if lsb { CFG2_LSBFRST } else { 0 },
            2,
        );
        let mut p = Trace::default();
        let w = 0xf1234567u32;
        let width = if bits <= 8 {
            1
        } else if bits <= 16 {
            2
        } else {
            4
        };
        for _ in 0..2 {
            s.write(TXDR, w, !0u32 >> (32 - width * 8), Tick(0));
        }
        s.write(CR1, GO, !0, Tick(0));
        let t = Tick(((bits + if ss { 5 } else { 0 }) << (br + 1)) as u64);
        assert_eq!(s.next_event(), Some(t));
        s.sync(t, &mut p);
        let wire = if lsb {
            w.reverse_bits() >> (32 - bits)
        } else {
            w & (!0u32 >> (32 - bits))
        };
        let mut expected = vec![];
        if bits > 16 {
            expected.push(((wire >> 16) as u16, (bits - 16) as u8));
        }
        expected.push((wire as u16, bits.min(16) as u8));
        assert_eq!(p.0, expected);
        // RM0433 §50.11.6. One 17–24 bit frame occupies fewer than four bytes.
        assert_eq!(sr(&s) & SR_RXWNE != 0, bits > 24);
        assert_eq!(s.read(RXDR, t), w & (!0u32 >> (32 - bits)));
        assert_eq!(
            s.next_event(),
            Some(Tick(t.0 + ((bits + 3) << (br + 1)) as u64))
        );
    }
}

#[test]
fn exact_endless_dma_and_clock_changes() {
    let mut s = setup(Caps::FULL, 7, CFG2_SSM | (1 << 17), 0);
    let mut p = Trace::default();
    s.set_kernel_ratio(5, 3, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.write(TXDR, 0, 255, Tick(0));
    for i in 1..=1000u64 {
        let t = Tick((80 * i).div_ceil(3));
        assert_eq!(s.next_event(), Some(t));
        s.write(TXDR, 1, 255, Tick(t.0 - 1));
        s.sync(t, &mut p);
        assert_eq!(sr(&s), SR_TXP);
    }
    let end = s.next_event().unwrap();
    s.set_kernel_ratio(2, 1, Tick(end.0 - 1));
    s.write(TXDR, 1, 255, Tick(end.0 - 1));
    s.set_clock_enabled(false, Tick(end.0 - 1));
    s.sync(end, &mut p);
    assert_eq!(p.0.len(), 1000);
    assert_eq!(s.next_event(), None);
    s.set_clock_enabled(true, end);
    assert_eq!(s.next_event(), Some(Tick(end.0 + 1)));
    s.sync(Tick(end.0 + 1), &mut p);
    assert_eq!(p.0.len(), 1001);
    assert_eq!(s.next_event(), Some(Tick(end.0 + 33)));
}

fn gated_frame() -> SpiV3 {
    let mut s = setup(Caps::FULL, 7, CFG2_SSM, 1);
    s.write(TXDR, 0xa5, 255, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    assert_eq!(s.next_event(), Some(Tick(16)));
    s.set_clock_enabled(false, Tick(6));
    s
}

#[test]
fn clock_gate_freezes_wire_until_remaining_ticks_elapse() {
    let mut s = gated_frame();
    let mut p = Trace::default();
    s.sync(Tick(40), &mut p);
    assert!(p.0.is_empty());
    assert_eq!(s.next_event(), None);
    assert_eq!(sr(&s) & (SR_RXP | SR_EOT), 0);
    s.set_clock_enabled(true, Tick(50));
    assert_eq!(s.next_event(), Some(Tick(60)));
    s.validate_restored().unwrap();
    s.sync(Tick(59), &mut p);
    assert!(p.0.is_empty());
    s.sync(Tick(60), &mut p);
    assert_eq!(s.read(RXDR, Tick(60)), 0xa5);
    s.sync(Tick(100), &mut p);
    assert_eq!(p.0, [(0xa5, 8)]);
}

#[test]
fn repeated_clock_writes_preserve_pause_interval() {
    let mut s = gated_frame();
    s.set_clock_enabled(false, Tick(12));
    s.set_clock_enabled(true, Tick(20));
    s.set_clock_enabled(true, Tick(25));
    assert_eq!(s.next_event(), Some(Tick(30)));
}

#[test]
fn restore_gated_frame_with_pending_suspend() {
    let mut s = gated_frame();
    s.write(CR1, GO | CR1_CSUSP, !0, Tick(8));
    let bytes = serde_json::to_vec(&s).unwrap();
    let mut restored: SpiV3 = serde_json::from_slice(&bytes).unwrap();
    restored.validate_restored().unwrap();
    assert_eq!(restored.next_event(), None);
    restored.set_kernel_ratio(2, 1, Tick(25));
    restored.set_clock_enabled(true, Tick(30));
    assert_eq!(restored.next_event(), Some(Tick(40)));
    restored.sync(Tick(40), &mut Trace::default());
    assert_ne!(sr(&restored) & SR_SUSP, 0);
}

#[test]
fn restore_rejects_inconsistent_clock_pause() {
    let paused = serde_json::to_value(gated_frame()).unwrap();
    for (key, value) in [
        ("clock_enabled", serde_json::json!(true)),
        ("active", serde_json::Value::Null),
        ("gated_at", serde_json::Value::Null),
    ] {
        let mut state = paused.clone();
        state[key] = value;
        let bad: SpiV3 = serde_json::from_value(state).unwrap();
        assert!(bad.validate_restored().is_err(), "{key}");
    }
}

#[test]
fn abort_and_reset_discard_gated_frame() {
    let mut aborted = gated_frame();
    aborted.write(CR1, 0, !0, Tick(8));
    let mut reset = gated_frame();
    reset.reset();
    for mut s in [aborted, reset] {
        s.validate_restored().unwrap();
        assert_eq!(s.kernel_ratio(), None);
        s.set_clock_enabled(true, Tick(30));
        assert_eq!(s.next_event(), None);
    }
}

// RM0433 §§50.5.2 and 50.11.1. MASRX retains CSTART until SUSPC resumes clocking.
#[test]
fn overrun_or_auto_suspend() {
    for auto in [false, true] {
        let mut s = setup(Caps::BASIC, 7, CFG2_SSM, 0);
        let mut p = Trace::default();
        for i in 1..=9 {
            s.write(TXDR, i, 255, Tick(0));
        }
        s.write(CR1, GO | if auto { CR1_MASRX } else { 0 }, !0, Tick(0));
        s.write(TXDR, 10, 255, Tick(0));
        s.sync(Tick(160), &mut p);
        assert_eq!(p.0.len(), if auto { 8 } else { 9 });
        assert_eq!(
            sr(&s) & (SR_SUSP | SR_OVR),
            if auto { SR_SUSP } else { SR_OVR }
        );
        assert_eq!(s.read(RXDR, Tick(160)), 0x04030201);
        if auto {
            assert_ne!(s.peek(CR1).unwrap() & CR1_CSTART, 0);
            assert_eq!(s.next_event(), None);
            s.write(IFCR, IFCR_SUSPC, !0, Tick(160));
            s.sync(Tick(176), &mut p);
            assert_eq!(p.0.last(), Some(&(10, 8)));
        } else {
            s.write(IER, 64, !0, Tick(160));
            assert!(s.irq_line());
            s.write(CR1, 0, !0, Tick(160));
            // RM0433 SPI_SR.OVR clears on disable as well as OVRC.
            assert!(!s.irq_line());
        }
    }
}

// RM0433 §50.11.1. Only a disable cycle releases a software suspension.
#[test]
fn suspend_restart_abort_and_protection() {
    let mut s = setup(Caps::FULL, 7, CFG2_SSM, 4);
    let mut p = Trace::default();
    for r in [CFG1, CFG2, CR2] {
        let old = s.peek(r);
        s.write(r, 0, !0, Tick(0));
        assert_eq!(old, s.peek(r));
    }
    s.write(IER, 8, !0, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.write(CR1, GO | CR1_CSUSP, !0, Tick(0));
    assert!(s.irq_line());
    s.write(IFCR, SR_SUSP, !0, Tick(0));
    s.write(CR1, 0, !0, Tick(0));
    s.write(CR1, ON, !0, Tick(0));
    s.write(TXDR, 0x030201, 0xffff, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.write(CR1, GO | CR1_CSUSP, !0, Tick(3));
    assert!(!s.irq_line());
    s.sync(Tick(20), &mut p);
    assert!(s.irq_line());
    assert_eq!(sr(&s) >> 16, 3);
    assert_eq!(s.next_event(), None);
    s.write(IFCR, SR_SUSP, !0, Tick(20));
    s.write(CR1, GO, !0, Tick(20));
    assert_eq!(s.next_event(), None);
    assert_eq!(s.peek(CR1).unwrap() & CR1_CSTART, 0);
    s.write(CR1, 0, !0, Tick(20));
    s.write(CR1, GO, !0, Tick(20));
    assert_eq!(sr(&s) >> 16, 4);
    s.write(TXDR, 3, 255, Tick(21));
    assert_eq!(s.next_event(), Some(Tick(37)));
    s.write(CR1, 0, !0, Tick(22));
    assert_eq!(sr(&s), SR_TXP);
    s.write(CR1, GO, !0, Tick(23));
    s.sync(Tick(100), &mut p);
    assert_eq!(p.0, [(1, 8)]);
}

#[test]
fn irq_sources_and_fault() {
    let mut s = setup(Caps::FULL, 7, CFG2_SSM, 0);
    for (ie, expected) in [(1, false), (2, true), (4, false), (8, true), (0x5a0, false)] {
        s.write(IER, ie, !0, Tick(0));
        assert_eq!(s.irq_line(), expected);
    }
    s.write(TXDR, 1, 255, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.sync(Tick(16), &mut Trace::default());
    for ie in [1, 4] {
        s.write(IER, ie, !0, Tick(16));
        assert!(s.irq_line());
    }
    s.write(IER, 512, !0, Tick(16));
    s.write(CR1, CR1_SPE, !0, Tick(16));
    assert!(s.irq_line());
    assert_eq!(s.peek(CR1).unwrap() & CR1_SPE, 0);
    assert_eq!(s.peek(CFG2).unwrap() & CFG2_MASTER, 0);
    s.write(IFCR, SR_MODF, !0, Tick(16));
    assert!(!s.irq_line());
}

#[test]
fn unsupported_modes_and_limits() {
    for (r, v, why) in [
        (CFG1, 16, "DSIZE"),
        (CFG1, 2, "DSIZE"),
        (CFG1, 7 | (8 << 5), "FTHLV"),
        (CFG1, 7 | CFG1_CRCEN, "CRC"),
    ] {
        let mut s = SpiV3::new(Caps::BASIC);
        s.write(CFG2, CFG2_MASTER | CFG2_SSM, !0, Tick(0));
        s.write(r, v, !0, Tick(0));
        assert_eq!(s.unsupported(), None);
        s.write(CR1, GO, !0, Tick(0));
        assert!(s.unsupported().unwrap().contains(why));
    }
    for c in [Caps::FULL, Caps::BASIC] {
        let mut s = SpiV3::new(c);
        s.write(I2SCFGR, 15, !0, Tick(0));
        assert_eq!(s.unsupported().is_some(), c.i2s);
    }
}

proptest::proptest! {
 #[test]
 fn split_sync_and_restore(mut ticks in proptest::collection::vec(0u64..450,1..20),bits in 4u32..=32){
 let mut s=setup(Caps::FULL,bits-1,CFG2_SSM|CFG2_LSBFRST|0x20,0);
 s.set_kernel_ratio(7,5,Tick(0));
 for i in 1..=4{s.write(TXDR,i*0x12345678,!0,Tick(0));}
 s.write(CR1,GO,!0,Tick(0));
 let mut direct=s.clone();
 let mut p=Trace::default();
 let mut q=Trace::default();
 direct.sync(Tick(600),&mut p);
 ticks.sort();
 for t in ticks{
 s.sync(Tick(t),&mut q);
 let bytes=serde_json::to_vec(&s).unwrap();
 s=serde_json::from_slice(&bytes).unwrap();
 s.validate_restored().unwrap();
 s.rebuild_caches();
 assert_eq!(bytes,serde_json::to_vec(&s).unwrap());
 }
 s.sync(Tick(600),&mut q);
 assert_eq!(p.0,q.0);
 assert_eq!(serde_json::to_vec(&direct).unwrap(),serde_json::to_vec(&s).unwrap());
 }
}

#[test]
fn multiple_frames_can_end_on_one_tick() {
    let mut s = setup(Caps::FULL, 3, CFG2_SSM, 4);
    s.set_kernel_ratio(1, 24, Tick(0));
    s.write(TXDR, 0xf1f2f3f4, !0, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    let mut p = Trace::default();
    s.sync(Tick(1), &mut p);
    assert_eq!(p.0, [(4, 4), (3, 4), (2, 4)]);
    assert_eq!(s.next_event(), Some(Tick(2)));
}

#[test]
// RM0433 §§50.4.11, 50.4.14. DMA must wait for SPE before writing the FIFO.
fn dma_preload_and_halfword_frames() {
    let mut s = SpiV3::new(Caps::BASIC);
    s.write(CFG1, 15 | CFG1_RXDMAEN | CFG1_TXDMAEN, !0, Tick(0));
    s.write(CFG2, CFG2_MASTER | CFG2_SSM, !0, Tick(0));
    assert!(!s.tx_dma_request());
    s.write(CR1, GO, !0, Tick(0));
    assert!(s.tx_dma_request());
    s.write(TXDR, 0xab00, 0xff00, Tick(0));
    assert_eq!(s.next_event(), None);
    s.write(TXDR, 0x12, 255, Tick(0));
    assert_eq!(s.next_event(), None);
    s.write(TXDR, 0x12ab, 0xffff, Tick(0));
    s.write(TXDR, 0x34560000, 0xffff0000, Tick(0));
    let mut p = Trace::default();
    s.sync(Tick(32), &mut p);
    assert!(s.tx_dma_request() && s.rx_dma_request());
    assert_eq!(sr(&s) >> 13, 1);
    assert_eq!(sr(&s) & SR_TXC, 0);
    s.sync(Tick(64), &mut p);
    assert_ne!(sr(&s) & SR_TXC, 0);
    assert_eq!(s.read_lanes(RXDR, 255, Tick(64)), 0);
    assert_eq!(s.read(RXDR, Tick(64)), 0x345612ab);
}

#[test]
fn invalid_restore_rejected() {
    let mut s = setup(Caps::FULL, 7, CFG2_SSM, 3);
    s.write(TXDR, 1, 255, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    for (key, value) in [
        ("den", 0),
        ("remaining", 4),
        ("cr1", 0),
        ("flags", 1),
        ("cfg1", 0),
    ] {
        let mut state = serde_json::to_value(&s).unwrap();
        state[key] = value.into();
        let bad: SpiV3 = serde_json::from_value(state).unwrap();
        assert!(bad.validate_restored().is_err());
    }
}

#[test]
fn suspend_on_final_frame_after_restore() {
    let mut s = setup(Caps::FULL, 31 | CFG1_TXDMAEN, CFG2_SSM, 1);
    s.write(TXDR, 0x12345678, !0, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.write(IFCR, SR_TXTF, !0, Tick(5));
    assert!(!s.tx_dma_request());
    s.write(CR1, GO | CR1_CSUSP, !0, Tick(10));
    let bytes = serde_json::to_vec(&s).unwrap();
    let mut restored: SpiV3 = serde_json::from_slice(&bytes).unwrap();
    restored.validate_restored().unwrap();
    for spi in [&mut s, &mut restored] {
        let mut p = Trace::default();
        spi.sync(Tick(64), &mut p);
        assert_eq!(p.0, [(0x1234, 16), (0x5678, 16)]);
        assert_eq!(
            sr(spi) & (SR_SUSP | SR_EOT | SR_TXC),
            SR_SUSP | SR_EOT | SR_TXC
        );
        assert!(!spi.tx_dma_request());
    }
    assert_eq!(
        serde_json::to_vec(&s).unwrap(),
        serde_json::to_vec(&restored).unwrap()
    );
}

#[test]
fn software_nss_faults_only_at_active_level() {
    for (polarity, level, fault) in [
        (0, 0, true),
        (0, CR1_SSI, false),
        (CFG2_SSIOP, 0, false),
        (CFG2_SSIOP, CR1_SSI, true),
    ] {
        let mut s = SpiV3::new(Caps::FULL);
        s.write(CFG2, CFG2_MASTER | CFG2_SSM | polarity, !0, Tick(0));
        s.write(CR1, level, !0, Tick(0));
        assert_eq!(sr(&s) & SR_MODF, 0);
        s.write(CR1, CR1_SPE | level, !0, Tick(0));
        assert_eq!(sr(&s) & SR_MODF != 0, fault);
        assert_eq!(s.peek(CR1).unwrap() & CR1_SPE != 0, !fault);
        assert_eq!(s.peek(CFG2).unwrap() & CFG2_MASTER != 0, !fault);
    }
}

#[test]
fn master_nss_modes_require_enabled_hardware_nss() {
    for (mode, reason) in [
        (0, None),
        (CFG2_SSOE | CFG2_SSOM, None),
        (CFG2_SSM | CFG2_SSOE | CFG2_SSOM, None),
        (CFG2_SSOE, None),
    ] {
        let mut s = SpiV3::new(Caps::FULL);
        s.write(CFG2, CFG2_MASTER | mode, !0, Tick(0));
        assert_eq!(s.unsupported(), None);
        s.write(CR1, ON, !0, Tick(0));
        assert_eq!(s.unsupported(), reason);
    }
}

// RM0433 §50.5 and SPI_CFG1. UDRCFG selects the source of the missing frame.
#[test]
fn underrun_patterns() {
    for (mode, expected) in [(0, 0x42), (1, 0x12), (2, 0x34)] {
        let mut s = SpiV3::new(Caps::FULL);
        for (r, v) in [
            (CFG1, 7 | (mode << 9) | (1 << 11)),
            (UDRDR, 0x42),
            (CR1, CR1_SPE),
            (TXDR, 0x34),
        ] {
            s.write(r, v, if r == TXDR { 255 } else { !0 }, Tick(0));
        }
        assert_eq!(s.slave_frame(0x12, 8), Some(0x34));
        assert_eq!(s.slave_frame(0x13, 8), Some(expected));
        assert_ne!(sr(&s) & SR_UDR, 0);
    }
}

// RM0433 §50.5. CRC occupies wire time after TSIZE, without a FIFO entry.
#[test]
fn crc_phase_delays_eot() {
    let mut s = setup(Caps::FULL, 7 | CFG1_CRCEN | (7 << 16), CFG2_SSM, 1);
    let mut p = Trace::default();
    s.write(TXDR, 1, 255, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.sync(Tick(16), &mut p);
    assert_eq!(sr(&s) & SR_EOT, 0);
    assert_eq!(s.next_event(), Some(Tick(32)));
    s.validate_restored().unwrap();
    s.sync(Tick(32), &mut p);
    assert_eq!(p.0, [(1, 8), (7, 8)]);
    assert_eq!(sr(&s) & (SR_CRCE | SR_EOT), SR_EOT);
    assert_eq!(s.read(RXDR, Tick(32)), 1);
}

// RM0433 §50.5. SPI1..3 shift all 32 bits before the RX FIFO changes.
#[test]
fn external_wide_frame() {
    use mimop_stm32_common::ip::spi::External;
    let mut s = SpiV3::new(Caps::FULL);
    s.write(CFG1, 31, !0, Tick(0));
    s.write(CR1, CR1_SPE, !0, Tick(0));
    s.write(TXDR, 0x87654321, !0, Tick(0));
    s.external = Some(
        External::new(
            mimop::board_io::SpiTransfer {
                bus: 1,
                words: vec![0x1234, 0x5678],
                hz: 1,
            },
            Tick(0),
            1,
            32,
        )
        .unwrap(),
    );
    assert_eq!(s.next_event(), Some(Tick(32)));
    s.sync(Tick(32), &mut Trace::default());
    assert_eq!(s.read(RXDR, Tick(32)), 0x12345678);
    assert_eq!(
        External::take(&mut s.external).unwrap().words,
        [Some(0x8765), Some(0x4321)]
    );
}

// RM0433 §50.5, underrun flag. UDRDET=00 inserts an unpredictable frame.
#[test]
fn underrun_needs_acknowledgement() {
    let mut s = SpiV3::new(Caps::FULL);
    for (r, v) in [(UDRDR, 0xa5), (IER, IER_UDRIE), (CR1, CR1_SPE)] {
        s.write(r, v, !0, Tick(0));
    }
    assert_eq!(s.slave_frame(0, 8), None);
    assert!(s.irq_line());
    s.write(TXDR, 0x11, 255, Tick(0));
    assert_eq!(s.slave_frame(0, 8), Some(0xa5));
    s.write(IFCR, IFCR_UDRC, !0, Tick(0));
    assert!(!s.irq_line());
    assert_eq!(s.slave_frame(0, 8), Some(0xa5));
    assert!(!s.irq_line());
    assert_eq!(s.slave_frame(0, 8), Some(0x11));
}

// RM0433 §50.5. Different initialization patterns must cause CRCE on loopback.
#[test]
fn crc_initialization_independent() {
    let mut s = SpiV3::new(Caps::FULL);
    for (r, v) in [
        (CFG1, 7 | CFG1_CRCEN | (15 << 16)),
        (CFG2, CFG2_MASTER | CFG2_SSM),
        (CR2, 1),
        (CRCPOLY, 0x11021),
        (IER, IER_CRCEIE),
        (CR1, GO | CR1_TCRCI),
        (TXDR, 0),
    ] {
        s.write(r, v, !0, Tick(0));
    }
    let mut p = Trace::default();
    s.sync(Tick(48), &mut p);
    assert_eq!(p.0, [(0, 8), (0xe1f0, 16)]);
    assert_eq!(sr(&s) & (SR_EOT | SR_CRCE), SR_EOT | SR_CRCE);
    assert!(s.irq_line());
    s.write(IFCR, IFCR_CRCEC, !0, Tick(48));
    assert!(!s.irq_line());
}

// RM0433 §50.5. COMM=10 and half-duplex input generate clocks without TXDR.
#[test]
fn autonomous_input_and_residual_dma() {
    for mode in [2, 3] {
        let mut s = setup(
            Caps::FULL,
            7 | CFG1_RXDMAEN | CFG1_TXDMAEN | (3 << 5),
            CFG2_SSM | (mode << 17),
            2,
        );
        s.write(CR1, GO, !0, Tick(0));
        let mut p = Trace::default();
        assert!(!s.tx_dma_request());
        s.sync(Tick(31), &mut p);
        assert!(!s.rx_dma_request());
        s.sync(Tick(32), &mut p);
        assert!(s.rx_dma_request());
        assert_ne!(sr(&s) & SR_EOT, 0);
        assert_eq!(p.0.len(), 2);
    }
}

// RM0433 §50.11.2, SPI_SR.TSERF and SPI_IFCR.TSERFC.
#[test]
fn chained_reload_keeps_clock_and_interrupts_at_each_boundary() {
    let mut s = setup(Caps::FULL, 7 | CFG1_TXDMAEN, CFG2_SSM, 2 | (2 << 16));
    let mut p = Trace::default();
    s.write(IER, IER_TSERFIE, !0, Tick(0));
    s.write(CR2, 7 | (3 << 16), !0, Tick(0));
    assert_eq!(s.peek(CR2), Some(2 | (2 << 16)));
    s.write(TXDR, 0x0201, 0xffff, Tick(0));
    s.write(TXDR, 0x0403, 0xffff, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.sync(Tick(31), &mut p);
    assert_eq!(sr(&s) >> SR_CTSIZE_SHIFT, 1);
    assert!(!s.irq_line());
    s.validate_restored().unwrap();
    s.sync(Tick(32), &mut p);
    assert_eq!(s.peek(CR2), Some(2));
    assert_eq!(sr(&s) >> SR_CTSIZE_SHIFT, 2);
    assert_eq!(sr(&s) & (SR_EOT | SR_TSERF), SR_TSERF);
    assert!(s.irq_line());
    let mut s: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    s.validate_restored().unwrap();
    s.write(CR2, 1 << 16, !0, Tick(33));
    assert_eq!(s.peek(CR2), Some(2 | (1 << 16)));
    assert!(!s.irq_line());
    s.write(IFCR, IFCR_TXTFC, !0, Tick(33));
    assert!(s.tx_dma_request());
    s.write(TXDR, 5, 255, Tick(33));
    s.sync(Tick(64), &mut p);
    assert!(s.irq_line());
    assert_eq!(s.peek(CR2), Some(1));
    s.write(IFCR, IFCR_TSERFC, !0, Tick(64));
    assert!(!s.irq_line());
    s.sync(Tick(80), &mut p);
    assert_eq!(p.0, [(1, 8), (2, 8), (3, 8), (4, 8), (5, 8)]);
    assert_ne!(sr(&s) & SR_EOT, 0);
    assert_eq!(s.next_event(), None);
}

// RM0433 §50.4.11, §50.5.3. Only the final segment ends with a CRC.
#[test]
fn reload_discards_padding_without_restarting_crc() {
    let mut s = setup(
        Caps::FULL,
        7 | CFG1_CRCEN | (7 << 16),
        CFG2_SSM,
        1 | (1 << 16),
    );
    let mut p = Trace::default();
    s.write(TXDR, 0xffffff01, !0, Tick(0));
    s.write(TXDR, 0xffffff02, !0, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.sync(Tick(47), &mut p);
    assert_eq!(p.0, [(1, 8), (2, 8)]);
    assert_eq!(sr(&s) & (SR_TSERF | SR_EOT), SR_TSERF);
    s.sync(Tick(48), &mut p);
    assert_eq!(p.0[2], (0x1b, 8));
    assert_eq!(sr(&s) & (SR_EOT | SR_CRCE), SR_EOT);
}

// RM0433 §50.5.2, §50.11.1 and SPI_SR.MODF.
#[test]
fn mode_fault_blocks_enable_and_releases_configuration_lock() {
    let mut s = SpiV3::new(Caps::FULL);
    s.write(CFG2, CFG2_MASTER | CFG2_SSM, !0, Tick(0));
    s.write(CR1, CR1_IOLOCK, !0, Tick(0));
    s.write(CFG2, 0, !0, Tick(0));
    assert_eq!(s.peek(CFG2), Some(CFG2_MASTER | CFG2_SSM));
    s.write(CR1, CR1_SPE, CR1_SPE, Tick(1));
    assert_ne!(sr(&s) & SR_MODF, 0);
    s.write(CR1, ON | CR1_IOLOCK, !0, Tick(2));
    assert_eq!(s.peek(CR1).unwrap() & (CR1_SPE | CR1_IOLOCK), 0);
    s.write(IFCR, IFCR_MODFC, !0, Tick(3));
    s.write(CFG2, CFG2_MASTER | CFG2_SSM, !0, Tick(4));
    s.write(CR1, ON, !0, Tick(5));
    assert_eq!(s.peek(CR1), Some(ON));
}

// RM0433 §50.5.2 and SPI_SR. Draining a full FIFO does not acknowledge OVR.
#[test]
fn overrun_discards_until_ack_and_disable_clears_errors() {
    let mut s = SpiV3::new(Caps::BASIC);
    s.write(CFG2, 2 << CFG2_COMM_SHIFT, !0, Tick(0));
    s.write(IER, IER_OVRIE, !0, Tick(0));
    s.write(CR1, CR1_SPE, !0, Tick(0));
    for i in 0..8 {
        s.slave_frame(i, 8);
    }
    assert!(!s.irq_line());
    s.slave_frame(8, 8);
    assert!(s.irq_line());
    assert_eq!(s.read(RXDR, Tick(1)), 0x03020100);
    s.slave_frame(9, 8);
    s.write(IFCR, IFCR_OVRC, !0, Tick(2));
    assert!(!s.irq_line());
    s.slave_frame(10, 8);
    assert_eq!(s.read(RXDR, Tick(3)), 0x07060504);
    assert_eq!(s.read(RXDR, Tick(3)), 10);
    for i in 0..9 {
        s.slave_frame(i, 8);
    }
    assert!(s.irq_line());
    s.write(CR1, 0, !0, Tick(4));
    assert!(!s.irq_line());
}

// RM0433 §50.4.7–8. A low NSS at enable is not a selection edge.
#[test]
fn slave_shift_register_restores_after_three_samples() {
    let mut s = SpiV3::new(Caps::FULL);
    s.write(CR1, CR1_SPE, !0, Tick(0));
    s.write(TXDR, 0xb6, 255, Tick(0));
    assert_eq!(s.slave_pads(false, false, false), None);
    s.slave_pads(true, false, false);
    assert_eq!(s.slave_pads(false, false, false), Some(true));
    for bit in (0..8).rev() {
        assert_eq!(
            s.slave_pads(false, true, 0x37 & (1 << bit) != 0),
            Some(0xb6 & (1 << bit) != 0)
        );
        if bit == 5 {
            s = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
            s.validate_restored().unwrap();
        }
        s.slave_pads(false, false, false);
    }
    assert_eq!(s.read(RXDR, Tick(20)), 0x37);
}

// RM0433 §50.4.8 and SPI_CFG1.MBR. Multiple edges can share a CPU tick.
#[test]
fn fractional_master_edges_match_frame_path_after_restore() {
    for (num, den) in [(1, 3), (5, 3), (3, 1)] {
        let mut s = setup(Caps::FULL, 7, CFG2_SSM | CFG2_LSBFRST, 3);
        s.set_kernel_ratio(num, den, Tick(0));
        s.write(TXDR, 0x346a1c, !0, Tick(0));
        s.write(CR1, GO, !0, Tick(0));
        let mut frames = s.clone();
        assert!(s.observe_edges());
        let mut count = 0;
        let mut edges = |clock, data: Option<bool>| {
            count += 1;
            assert_eq!(clock, count % 2 == 1);
            data.unwrap()
        };
        let split = Tick((7 * num).div_ceil(den));
        s.sync_edges(split, &mut edges);
        let mut restored: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        restored.validate_restored().unwrap();
        while let Some(tick) = restored.next_event() {
            restored.sync_edges(tick, &mut edges);
        }
        assert_eq!(count, 48);
        frames.sync(Tick(200), &mut Trace::default());
        assert_eq!(
            serde_json::to_vec(&restored).unwrap(),
            serde_json::to_vec(&frames).unwrap()
        );
    }
}

// RM0433 §50.11 SPI_SR. Empty FIFOs do not imply an idle shifter.
#[test]
fn empty_fifo_polling_during_unbounded_frame() {
    for (cap, bits) in [(Caps::BASIC, 8), (Caps::FULL, 16), (Caps::FULL, 32)] {
        let mut s = setup(cap, bits - 1, CFG2_SSM, 0);
        assert_eq!(sr(&s), SR_TXP | SR_TXC);
        s.write(TXDR, 0x55, u32::MAX >> (32 - bits), Tick(0));
        s.write(CR1, GO, !0, Tick(0));
        assert_eq!(sr(&s), SR_TXP);
        let end = s.next_event().unwrap();
        s.sync(end, &mut Trace::default());
        assert_ne!(sr(&s) & SR_RXP, 0);
        s.read(RXDR, end);
        assert_eq!(sr(&s), SR_TXP | SR_TXC);
    }
}

// RM0433 §50.5.1 fixes bit order and select behavior independently of Motorola options.
#[test]
fn ti_frame_ignores_software_nss_and_bit_order() {
    let ti = 1 << CFG2_SP_SHIFT;
    let cfg = ti | CFG2_SSM | CFG2_CPOL | CFG2_CPHA | CFG2_LSBFRST;
    let mut master = setup(Caps::FULL, 7, cfg | CFG2_SSIOP, 1);
    assert_eq!(sr(&master) & SR_MODF, 0);
    master.write(TXDR, 0x96, 255, Tick(0));
    master.write(CR1, GO, !0, Tick(0));
    let mut trace = Trace::default();
    master.sync(Tick(100), &mut trace);
    assert_eq!(trace.0, [(0x96, 8)]);
    let mut slave = SpiV3::new(Caps::FULL);
    for (r, v) in [(CFG1, 7), (CFG2, cfg), (CR1, ON), (TXDR, 0x69)] {
        slave.write(r, v, if r == TXDR { 255 } else { !0 }, Tick(0));
    }
    assert_eq!(slave.slave_frame(0x96, 8), Some(0x69));
    assert_eq!(slave.read(RXDR, Tick(0)), 0x96);
}

// RM0433 §50.5.1, Fig.624. A pulse leads the first word and overlaps the preceding LSB.
#[test]
fn ti_sync_pulses_and_falling_edge_sampling() {
    let ti = 1 << CFG2_SP_SHIFT;
    let mut m = setup(Caps::FULL, 7, ti | CFG2_CPOL | CFG2_LSBFRST, 2);
    let mut s = SpiV3::new(Caps::FULL);
    for (r, v) in [(CFG1, 7), (CFG2, ti), (CR1, ON), (TXDR, 0x1234)] {
        s.write(r, v, if r == TXDR { 65535 } else { !0 }, Tick(0));
    }
    m.write(TXDR, 0xfa31, 65535, Tick(0));
    m.write(CR1, GO, !0, Tick(0));
    assert!(m.observe_edges());
    let mut bits = 0;
    let mut pulses = Vec::new();
    for t in 1..=34 {
        assert_eq!(m.next_event(), Some(Tick(t)));
        m.sync_selected_edges(Tick(t), |ck, mosi, fs| {
            assert_eq!(ck, t % 2 == 1);
            if !ck {
                if fs {
                    pulses.push(bits);
                }
                bits += 1;
            }
            s.slave_pads(fs, ck, mosi.unwrap_or(false)).unwrap_or(false)
        });
    }
    assert_eq!(pulses, [0, 8]);
    assert_eq!(s.read(RXDR, Tick(34)), 0xfa31);
    assert_eq!(m.read(RXDR, Tick(34)), 0x1234);
    assert_eq!(sr(&s) & SR_TIFRE, 0);
    for fs in [true, false, true] {
        s.slave_pads(fs, true, false);
        s.slave_pads(fs, false, false);
    }
    assert_ne!(sr(&s) & SR_TIFRE, 0);
}

// RM0433 §50.5, Fig.625. Check capture separately from the unspecified
// propagation delay. UDRDET=10 samples NSS, not subsequent word boundaries.
#[test]
fn underrun_capture_edges() {
    for detect in 0..=2 {
        let mut s = SpiV3::new(Caps::FULL);
        for (r, v) in [(CFG1, 7 | (detect << 11)), (IER, IER_UDRIE), (CR1, CR1_SPE)] {
            s.write(r, v, !0, Tick(0));
        }
        if detect != 0 {
            s.write(TXDR, 0x85, 255, Tick(0));
        }
        s.slave_pads(true, false, false);
        s.slave_pads(false, false, false);
        assert!(!s.irq_line());
        for n in 0..16 {
            s.slave_pads(false, true, false);
            assert_eq!(
                s.irq_line(),
                detect == 0 || detect == 1 && n >= 7,
                "{detect} {n}"
            );
            s.slave_pads(false, false, false);
        }
        s.slave_pads(true, false, false);
        s.slave_pads(false, false, false);
        assert!(s.irq_line());
    }
}

// RM0433 §50.4, Fig. 620. MIDI=0 and MIDI=1 leave no room for an NSS pulse.
#[test]
fn interleaved_select_threshold() {
    #[derive(Default)]
    struct Peer(u8);
    impl SpiBus for Peer {
        fn exchange(&mut self, word: u16, _: u8) -> u16 {
            word
        }
        fn pulse(&mut self) {
            self.0 += 1;
        }
    }
    for gap in 0..=15 {
        let mut s = setup(Caps::FULL, 7, CFG2_SSOE | CFG2_SSOM | gap << 4, 2);
        s.write(TXDR, 0xa534, 65535, Tick(0));
        s.write(CR1, GO, !0, Tick(0));
        let mut peer = Peer::default();
        assert_eq!(s.next_event(), Some(Tick(16)));
        s.sync(Tick(16), &mut peer);
        assert_eq!(peer.0, u8::from(gap > 1), "MIDI={gap}");
        assert_eq!(s.next_event(), Some(Tick(32 + 2 * u64::from(gap))));
        s.sync(Tick(70), &mut peer);
        assert_eq!(peer.0, u8::from(gap > 1));
    }
}

// RM0433 §§50.5.3, 50.11.1 and 50.11.6. A software stop cancels the pending CRC on disable.
#[test]
fn suspend_before_crc() {
    let mut s = setup(Caps::FULL, 7 | CFG1_CRCEN | (7 << 16), CFG2_SSM, 1);
    let mut p = Trace::default();
    s.write(TXDR, 1, 255, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    s.write(CR1, GO | CR1_CSUSP, !0, Tick(10));
    s.sync(Tick(16), &mut p);
    assert_eq!(sr(&s) & (SR_SUSP | SR_EOT), SR_SUSP);
    assert_eq!(s.next_event(), None);
    let mut s: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    s.validate_restored().unwrap();
    s.write(IFCR, SR_SUSP | SR_TXTF, !0, Tick(20));
    let mut s: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    s.validate_restored().unwrap();
    s.write(CR1, GO, !0, Tick(20));
    assert_eq!(sr(&s) >> 16, 0);
    assert_eq!(s.next_event(), None);
    s.write(CR1, 0, !0, Tick(21));
    assert_eq!(s.peek(TXCRC), Some(7));
    s.write(CR1, GO, !0, Tick(22));
    s.write(TXDR, 2, 255, Tick(22));
    s.sync(Tick(54), &mut p);
    assert_eq!(p.0, [(1, 8), (2, 8), (14, 8)]);
    assert_eq!(sr(&s) & (SR_EOT | SR_CRCE), SR_EOT);
}

// RM0433 §50.5.3 and §50.11.10. The polynomial includes its leading term.
#[test]
fn polynomial_must_cover_data() {
    for (poly, valid) in [(0x83, false), (0x107, true), (0x11021, true)] {
        let mut s = SpiV3::new(Caps::FULL);
        for (o, v) in [
            (CRCPOLY, poly),
            (CFG1, 7 | CFG1_CRCEN | (7 << 16)),
            (CR2, 1),
            (CR1, CR1_SPE),
        ] {
            s.write(o, v, !0, Tick(0));
        }
        assert_eq!(s.unsupported().is_none(), valid);
    }
}

// RM0433 §50.6. Slave SCK supplies the clock after the kernel clock stops.
#[test]
fn slave_sck_without_kernel() {
    for pads in [false, true] {
        let mut s = SpiV3::new(Caps::FULL);
        s.write(CR2, 1, !0, Tick(0));
        s.write(CR1, CR1_SPE, !0, Tick(0));
        s.write(TXDR, 0x73, 255, Tick(0));
        s.set_clock_enabled(false, Tick(1));
        assert_eq!(s.next_event(), None);
        if pads {
            s.slave_pads(true, false, false);
            s.slave_pads(false, false, false);
            for bit in (0..8).rev() {
                assert_eq!(
                    s.slave_pads(false, true, 0x52 & (1 << bit) != 0),
                    Some(0x73 & (1 << bit) != 0)
                );
                s.slave_pads(false, false, false);
            }
        } else {
            assert_eq!(s.slave_frame(0x52, 8), Some(0x73));
        }
        assert_ne!(sr(&s) & SR_EOT, 0);
        s.set_clock_enabled(true, Tick(20));
        assert_eq!(s.read(RXDR, Tick(20)), 0x52);
    }
}

// RM0433 §50.5.1, Fig. 624. Use the middle of the 2–4 cycle release window.
#[test]
fn ti_slave_hold_uses_last_edge_in_batch() {
    let ti = 1 << CFG2_SP_SHIFT;
    let mut m = setup(Caps::FULL, 7, ti, 1);
    let mut s = SpiV3::new(Caps::FULL);
    s.set_kernel_ratio(5, 2, Tick(0));
    for (r, v) in [(CFG1, 7), (CFG2, ti), (CR1, ON), (TXDR, 0x01010101)] {
        s.write(r, v, !0, Tick(0));
    }
    m.write(TXDR, 0, 255, Tick(0));
    m.write(CR1, GO, !0, Tick(0));
    assert!(m.observe_edges());
    m.sync_timed_edges(Tick(32), |at, ck, data, fs| {
        s.slave_pads_at(at, fs, ck, data.unwrap_or(false))
            .unwrap_or(false)
    });
    assert_eq!(s.next_event(), Some(Tick(28)));
    let mut restored: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    restored.validate_restored().unwrap();
    assert!(!restored.release_miso(Tick(27)));
    assert!(restored.release_miso(Tick(28)));
    assert_eq!(restored.next_event(), None);
    s.slave_pads_at(Tick(19), true, true, false);
    s.slave_pads_at(Tick(20), true, false, false);
    assert_eq!(s.next_event(), None);
    assert!(!s.release_miso(Tick(28)));
}

// RM0433 §§50.11.11–12. TXCRC and RXCRC are read-only, even before SPE.
#[test]
fn calculated_crc_registers_are_read_only() {
    for caps in [Caps::FULL, Caps::BASIC] {
        let mut s = SpiV3::new(caps);
        for reg in [TXCRC, RXCRC] {
            let reset = s.peek(reg);
            s.write(reg, !0, !0, Tick(0));
            assert_eq!(s.peek(reg), reset);
            assert_eq!(s.writable_mask(reg), 0);
        }
    }
}

// RM0433 §§50.4.11, 50.11.6. A 32-bit access transfers exactly one 17–24 bit frame.
#[test]
fn three_byte_fifo_depth_and_residual_flags() {
    for bits in 17..=24 {
        let mut s = setup(
            Caps::FULL,
            (bits - 1) | CFG1_TXDMAEN | CFG1_RXDMAEN,
            CFG2_SSM,
            0,
        );
        for n in 1..=5 {
            assert!(s.tx_dma_request_for(4));
            s.write(TXDR, 0xff010000 | n, !0, Tick(0));
        }
        assert!(!s.tx_dma_request());
        s.write(CR1, GO, !0, Tick(0));
        let mut p = Trace::default();
        for n in 1..=5 {
            let tick = Tick(u64::from(n * 2 * bits));
            s.sync(tick, &mut p);
            assert_eq!(
                sr(&s) & (SR_OVR | SR_RXPLVL_MASK | SR_RXWNE),
                if n > 1 { SR_RXWNE } else { 0 }
            );
            assert!(s.rx_dma_request());
            if n == 3 {
                s = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
                s.validate_restored().unwrap();
            }
        }
        assert_eq!(s.next_event(), None);
        for n in 1..=5 {
            assert_eq!(s.read(RXDR, Tick(300)), 0x10000 | n);
        }
        assert!(!s.rx_dma_request());
    }
}

// RM0433 §§50.4.11, 50.11.6. The sixth 24-bit frame overflows a 16-byte FIFO.
#[test]
fn three_byte_overrun_on_sixth_frame() {
    let mut s = setup(Caps::FULL, 23, CFG2_SSM | 2 << CFG2_COMM_SHIFT, 6);
    s.write(IER, SR_OVR, !0, Tick(0));
    s.write(CR1, GO, !0, Tick(0));
    let mut p = Trace::default();
    s.sync(Tick(287), &mut p);
    assert!(!s.irq_line());
    s.sync(Tick(288), &mut p);
    assert!(s.irq_line());
}

// RM0433 §§50.11.3, 50.11.10 and 50.11.13. SPI4–6 implement the 16-bit subset.
#[test]
fn limited_register_widths() {
    for caps in [Caps::FULL, Caps::BASIC] {
        let mut s = SpiV3::new(caps);
        for (reg, value, limited) in [
            (CFG1, (23 << 16) | 23, (7 << 16) | 7),
            (CRCPOLY, 0x1_1021, 0x1021),
            (UDRDR, 0xfedc_1234, 0x1234),
        ] {
            s.write(reg, value, !0, Tick(0));
            assert_eq!(
                s.peek(reg),
                Some(if caps.max_bits == 16 { limited } else { value })
            );
        }
    }
}

// RM0433 §§50.4.11 and 50.11.3. Both packets must fit at the selected data size.
#[test]
fn fifo_packet_limit() {
    for caps in [Caps::FULL, Caps::BASIC] {
        for (bits, bytes) in [(8, 1), (16, 2), (24, 3), (32, 4)] {
            if bits > caps.max_bits {
                continue;
            }
            let max = caps.fifo_bytes / (2 * bytes);
            for frames in [max, max + 1] {
                let mut s = SpiV3::new(caps);
                s.write(
                    CFG1,
                    u32::from(bits - 1) | ((frames as u32 - 1) << 5),
                    !0,
                    Tick(0),
                );
                s.write(CR1, CR1_SPE, !0, Tick(0));
                assert_eq!(s.unsupported().is_none(), frames == max);
            }
        }
    }
}

// RM0433 §50.4.11. Disabled writes are discarded, even before the first enable.
#[test]
fn disabled_tx_fifo_stays_empty() {
    let mut s = SpiV3::new(Caps::FULL);
    s.write(CFG1, 7, !0, Tick(0));
    s.write(CFG2, CFG2_MASTER | CFG2_SSM, !0, Tick(0));
    s.write(TXDR, 0xa5, 255, Tick(0));
    s.write(CR1, GO, !0, Tick(1));
    assert_eq!(s.next_event(), None);
}

// RM0433 §50.4.11. A final partial packet needs only one byte of free space.
#[test]
fn short_last_packet_unblocks_dma() {
    let mut s = setup(Caps::BASIC, 7 | (3 << 5) | CFG1_TXDMAEN, CFG2_SSM, 9);
    s.write(IER, IER_TXPIE, !0, Tick(0));
    s.write(TXDR, 0x03020100, !0, Tick(0));
    s.write(TXDR, 0x07060504, !0, Tick(0));
    assert!(!s.tx_dma_request_for(4) && !s.irq_line());
    s.write(CR1, GO, !0, Tick(1));
    assert!(s.tx_dma_request_for(4) && s.irq_line());
    s.write(TXDR, 0xffeedd08, !0, Tick(1));
    assert_eq!(sr(&s) & (SR_TXTF | SR_TXP), SR_TXTF);
    assert!(!s.tx_dma_request() && !s.irq_line());
    let mut bus = Trace::default();
    s.sync(Tick(145), &mut bus);
    assert_eq!(bus.0, (0..9).map(|i| (i, 8)).collect::<Vec<_>>());
}

// RM0433 §§50.4.11, 50.11.1 and 50.11.6. Preserve the transaction across automatic SUSP.
#[test]
fn masrx_waits_for_ack_with_nss_active() {
    for comm in [2, 3] {
        let mut s = setup(
            Caps::BASIC,
            7 | CFG1_RXDMAEN,
            CFG2_SSOE | (comm << 17) | 3,
            9,
        );
        let mut p = Trace::default();
        s.write(IER, IER_EOTIE, !0, Tick(0));
        s.write(CR1, GO | CR1_MASRX, !0, Tick(0));
        s.sync(Tick(133), &mut p);
        assert!(!s.irq_line());
        s.sync(Tick(134), &mut p);
        assert_eq!(p.0.len(), 8);
        assert_eq!(sr(&s) & (SR_SUSP | SR_OVR), SR_SUSP);
        assert!(s.irq_line() && s.rx_dma_request() && s.nss_active());
        assert_eq!(s.next_event(), None);
        s.write(IFCR, IFCR_SUSPC, !0, Tick(135));
        assert!(s.irq_line());
        let mut s: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        s.validate_restored().unwrap();
        s.read(RXDR, Tick(136));
        s.read(RXDR, Tick(136));
        assert!(!s.rx_dma_request());
        s.write(IER, IER_EOTIE, !0, Tick(137));
        assert_eq!(s.next_event(), None);
        s.write(IFCR, IFCR_SUSPC, !0, Tick(140));
        assert!(!s.irq_line());
        assert_eq!(s.next_event(), Some(Tick(156)));
        s.sync(Tick(156), &mut p);
        assert_eq!(p.0.len(), 9);
        assert_eq!(sr(&s) & (SR_SUSP | SR_EOT | SR_OVR), SR_EOT);
        assert!(s.irq_line() && !s.nss_active());
    }
}

// RM0433 §50.5.2, note after Fig. 625. Acknowledge at idle SCK after refilling.
#[test]
fn idle_underrun_clear_retains_one_pattern() {
    for phase in [0, CFG2_CPHA] {
        for disable in [false, true] {
            let mut s = SpiV3::new(Caps::BASIC);
            for (reg, value) in [
                (CFG1, 7 | (1 << CFG1_UDRDET_SHIFT)),
                (CFG2, phase),
                (UDRDR, 0x96),
                (CR1, CR1_SPE),
            ] {
                s.write(reg, value, !0, Tick(0));
            }
            let shift = |s: &mut SpiV3| {
                s.slave_pads(true, false, false);
                s.slave_pads(false, false, false);
                let mut word = 0u8;
                for _ in 0..8 {
                    let start = s.slave_pads(false, true, false);
                    let end = s.slave_pads(false, false, false);
                    let bit = if phase == 0 { start } else { end };
                    word = word << 1 | u8::from(bit.unwrap());
                }
                word
            };
            s.write(TXDR, 0x23, 255, Tick(0));
            assert_eq!(shift(&mut s), 0x23);
            assert_ne!(sr(&s) & SR_UDR, 0);
            s.write(TXDR, 0x41, 255, Tick(1));
            s.write(IFCR, IFCR_UDRC, !0, Tick(1));
            let mut s: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
            s.validate_restored().unwrap();
            if disable {
                s.write(CR1, 0, !0, Tick(2));
                s.write(CR1, CR1_SPE, !0, Tick(3));
                s.write(TXDR, 0x41, 255, Tick(3));
            } else {
                assert_eq!(shift(&mut s), 0x96);
                assert_eq!(sr(&s) & SR_UDR, 0);
            }
            assert_eq!(shift(&mut s), 0x41);
        }
    }
}

// RM0433 §50.5.1 Fig. 624. An unannounced word needs a complete sync clock,
// even when TXDR is refilled on the same tick as the preceding falling edge.
#[test]
fn ti_starved_master_restarts_with_a_sync_clock() {
    for delay in [0, 1, 13] {
        for observed in [false, true] {
            let mut s = setup(Caps::FULL, 7, 1 << CFG2_SP_SHIFT, 2);
            s.write(TXDR, 0x32, 255, Tick(0));
            s.write(CR1, GO, !0, Tick(0));
            let mut p = Trace::default();
            if observed {
                s.observe_edges();
                s.sync_timed_edges(Tick(18), |t, _, _, fs| {
                    assert_eq!(fs, t.0 <= 2);
                    false
                });
            } else {
                s.sync(Tick(18), &mut p);
            }
            assert_eq!(s.next_event(), None);
            let now = 18 + delay;
            s.write(TXDR, 0x53, 255, Tick(now));
            if observed {
                s.observe_edges();
                assert_eq!(s.next_event(), Some(Tick(now + 1)));
                let mut s2: SpiV3 =
                    serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
                s2.validate_restored().unwrap();
                let mut expected = now;
                s2.sync_timed_edges(Tick(now + 18), |t, _, _, fs| {
                    expected += 1;
                    assert_eq!(t, Tick(expected));
                    assert_eq!(fs, expected <= now + 2);
                    false
                });
                assert_eq!(expected, now + 18);
                s = s2;
            } else {
                assert_eq!(s.next_event(), Some(Tick(now + 18)));
                s.sync(Tick(now + 18), &mut p);
                assert_eq!(p.0, [(0x32, 8), (0x53, 8)]);
            }
            assert_ne!(sr(&s) & SR_EOT, 0);
        }
    }
}

// RM0433 §§50.5.1, 50.11.1. A stopped receiver cannot announce a continuous frame.
#[test]
fn ti_auto_suspend_does_not_announce_a_missing_word() {
    let mut s = setup(
        Caps::BASIC,
        7,
        (1 << CFG2_SP_SHIFT) | (2 << CFG2_COMM_SHIFT),
        9,
    );
    s.write(CR1, GO | CR1_MASRX, !0, Tick(0));
    s.observe_edges();
    let mut pulses = Vec::new();
    s.sync_timed_edges(Tick(130), |t, ck, _, fs| {
        if fs && !ck {
            pulses.push(t.0);
        }
        false
    });
    assert_eq!(pulses, [2, 18, 34, 50, 66, 82, 98, 114]);
    assert_ne!(sr(&s) & SR_SUSP, 0);
    s.read(RXDR, Tick(131));
    s.write(IFCR, IFCR_SUSPC, !0, Tick(132));
    s.observe_edges();
    assert_eq!(s.next_event(), Some(Tick(133)));
    s.sync_timed_edges(Tick(150), |t, _, _, fs| {
        assert_eq!(fs, t.0 <= 134);
        false
    });
    assert_ne!(sr(&s) & SR_EOT, 0);
}

// RM0433 §§50.5.3 and 50.11.2. A reload cannot put 0xffff in TSIZE with CRC enabled.
#[test]
fn crc_reload_limit() {
    let cfg = 7 | CFG1_CRCEN | (7 << CFG1_CRCSIZE_SHIFT);
    for size in [0x0001_fffe, 0xfffe_0001] {
        let s = setup(Caps::FULL, cfg, CFG2_SSM, size);
        assert_eq!(s.unsupported(), None);
    }
    let mut s = setup(Caps::FULL, cfg, CFG2_SSM, 1);
    s.write(CR2, 0xffff0000, 0xffff0000, Tick(0));
    assert_eq!(s.unsupported(), Some("SPI CRC configuration"));
    let s = setup(Caps::FULL, 7, CFG2_SSM, 0xffff0001);
    assert_eq!(s.unsupported(), None);
}

// RM0433 §§50.5.3 and 50.11.1. Only the single CRC frame follows the final TSER segment.
#[test]
fn masrx_reload_and_crc() {
    let mut s = setup(
        Caps::BASIC,
        7 | CFG1_CRCEN | (7 << 16),
        CFG2_SSM,
        8 | (1 << 16),
    );
    let mut p = Trace::default();
    s.write(TXDR, 0x04030201, !0, Tick(0));
    s.write(TXDR, 0x08070605, !0, Tick(0));
    s.write(CR1, GO | CR1_MASRX, !0, Tick(0));
    s.write(TXDR, 9, 255, Tick(1));
    s.sync(Tick(128), &mut p);
    assert_eq!(sr(&s) & (SR_TSERF | SR_SUSP | SR_EOT), SR_TSERF | SR_SUSP);
    assert_eq!(sr(&s) >> 16, 1);
    let mut s: SpiV3 = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
    s.validate_restored().unwrap();
    assert_eq!(s.read_lanes(RXDR, 255, Tick(129)), 1);
    s.write(IFCR, IFCR_SUSPC, !0, Tick(130));
    s.sync(Tick(146), &mut p);
    assert_eq!(s.next_event(), Some(Tick(162)));
    s.sync(Tick(162), &mut p);
    assert_eq!(p.0.len(), 10);
    assert_eq!(p.0[9], (0x85, 8));
    assert_eq!(sr(&s) & (SR_SUSP | SR_OVR | SR_CRCE | SR_EOT), SR_EOT);
}
