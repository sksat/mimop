// RM0390 §§27.3.2, 27.3.4, 27.3.7–8 and 27.5, RM0433 §§52.3 and 52.5.
// Feed each biphase half-bit at its recovered boundary, eight kernel clocks apart.
use mimop_stm32_common::ip::spdifrx::Receiver;
fn frame(r: &mut Receiver, pre: u8, data: u32) {
    let mut level = false;
    for i in (0..8).rev() {
        level = pre & (1 << i) != 0;
        r.symbol(0, level, 8);
    }
    for i in 0..28 {
        level = !level;
        r.symbol(0, level, 8);
        level ^= data & (1 << i) != 0;
        r.symbol(0, level, 8);
    }
}
fn locked(cfg: u32) -> Receiver {
    let mut r = Receiver::default();
    r.write(0, 7 | cfg, !0).unwrap();
    r.write(4, 32, !0).unwrap();
    frame(&mut r, 0xe2, 0);
    assert!(r.irq());
    r.write(12, 32, !0).unwrap();
    assert!(!r.irq());
    frame(&mut r, 0xe4, 0);
    r
}
#[test]
fn data_and_control() {
    let mut r = locked(1 << 10);
    for i in 0..8 {
        frame(&mut r, if i == 0 { 0xe8 } else { 0xe2 }, 0x6001234);
        assert!(r.data_dma());
        assert_eq!(r.read(16), if i == 0 { 0x1d001234 } else { 0x2d001234 });
        assert!(!r.data_dma());
        frame(&mut r, 0xe4, 0);
        assert_eq!(r.read(16), 0x30000000);
    }
    assert!(r.control_dma());
    assert_eq!(r.read(20), 0x1ff5555);
    assert!(!r.control_dma());
    assert_ne!(r.read(8) & 4, 0);
    r.write(12, 4, !0).unwrap();
    assert_eq!(r.read(8) & 4, 0);
}
#[test]
fn stereo_overrun_drops_a_pair() {
    let mut r = locked(8 | 16);
    frame(&mut r, 0xe8, 3);
    frame(&mut r, 0xe4, 5);
    frame(&mut r, 0xe2, 6);
    assert_ne!(r.read(8) & 8, 0);
    assert_eq!(r.read(16), 0x310);
    frame(&mut r, 0xe4, 9);
    assert_eq!(r.read(16), 0x530);
    assert!(!r.data_dma());
}

#[test]
fn restore_in_payload_and_timeout() {
    let mut r = locked(32);
    for i in (0..8).rev() {
        r.symbol(0, 0xe8 & (1 << i) != 0, 8);
    }
    for _ in 0..8 {
        r.symbol(0, true, 8);
        r.symbol(0, false, 8);
    }
    let mut r: Receiver = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
    assert!(r.valid());
    for _ in 0..20 {
        r.symbol(0, true, 8);
        r.symbol(0, false, 8);
    }
    frame(&mut r, 0xe4, 0);
    assert_eq!(r.read(16), 0xffff_0000);
    r.idle(8192);
    assert_ne!(r.read(8) & 256, 0);
    r.write(0, 0, !0).unwrap();
    assert_eq!(r.read(8) & 256, 0);
}

// RM0433 §§52.3.4–5, Table 444 and Figure 676. RM0390 §§27.3.3–4.
#[test]
fn recover_edges_and_track_thresholds() {
    use mimop::time::Tick;
    let mut r = Receiver::default();
    r.write(0, 0x4007, !0).unwrap();
    r.kernel(Tick(0), (3, 2));
    assert_eq!(r.next_event(), None);
    let mut time = 30000;
    let mut level = false;
    for i in 0..12 {
        let pre = if i == 10 {
            0xe8
        } else if i % 2 == 0 {
            0xe2
        } else {
            0xe4
        };
        let data = if i == 10 { 0x12345u32 } else { 0 };
        let mut stream = Vec::new();
        for j in (0..8).rev() {
            stream.push(pre & (1 << j) != 0);
        }
        for j in 0..28 {
            let next = !stream.last().unwrap();
            stream.push(next);
            stream.push(next ^ (data & (1 << j) != 0));
        }
        let invert = level;
        for bit in stream {
            if level != bit ^ invert {
                level = bit ^ invert;
                r.transition(0, level, Tick(time));
            }
            time += 12;
        }
        if i == 2 {
            assert_eq!(r.read(8) & 32, 0);
            r = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
            assert!(r.valid());
        }
        if i == 8 {
            assert_eq!(r.read(8) >> 16, 80);
            assert_eq!(r.read(24), 12 << 16 | 20);
            assert_eq!(r.read(8) & 32, 32);
        }
    }
    assert!(r.data_dma());
    assert_eq!(r.read(16) & 0xffffff, 0x12345);
}

// RM0433 §§52.3.5, 52.3.9 and RM0390 §27.3. No activity timeout in WFA.
#[test]
fn activity_timeout_and_retries() {
    use mimop::time::Tick;
    let mut r = Receiver::default();
    r.write(0, 0x14001, !0).unwrap();
    r.write(4, 64, !0).unwrap();
    r.kernel(Tick(0), (3, 2));
    for n in 1..=4 {
        r.transition(0, n % 2 == 1, Tick(n * 12));
        r.transition(1, n % 2 == 1, Tick(n * 12));
        if n < 4 {
            assert_eq!(r.next_event(), None);
        }
    }
    let due = Tick(48 + 12288);
    assert_eq!(r.next_event(), Some(due));
    r.sync(Tick(due.0 - 1));
    assert!(!r.irq());
    r.sync(due);
    assert!(r.irq());
    assert_eq!(r.read(8) & 256, 256);
    assert_eq!(r.next_event(), None);
    r.write(0, 0, !0).unwrap();
    r.write(0, 0x1001, !0).unwrap();
    r.kernel(due, (1, 1));
    for n in 1..=570 {
        r.transition(0, n % 2 == 1, Tick(due.0 + n * 8));
        if n == 150 {
            assert!(!r.irq());
        }
    }
    assert_eq!(r.read(8) & 128, 128);
}

// RM0390 §27.3.12 Table 172 and RM0433 §52.3.13 Table 446.
#[test]
fn live_masks_and_dma_preserve_queued_data() {
    let mut r = locked(0);
    frame(&mut r, 0xe8, 0x6001234);
    assert!(r.data_dma());
    r.write(0, 0x3fffb, !0).unwrap();
    assert_eq!(r.read(0), 0x7c3);
    assert!(!r.data_dma());
    assert_eq!(r.read(16), 0x1d001234);
    for n in 1..16 {
        frame(&mut r, if n % 2 == 0 { 0xe2 } else { 0xe4 }, 0x6001234);
        assert!(!r.data_dma());
        if n < 15 {
            assert_eq!(r.read(16), 0x1234);
        }
    }
    assert!(r.control_dma());
    r.write(0, 4, 0x404).unwrap();
    assert!(r.data_dma() && !r.control_dma());
    assert_eq!(r.read(16), 0x1234);
    assert_eq!(r.read(20), 0x1ffffff);
}

// RM0390 §27.3.12 and RM0433 §52.3.13. Format and stereo lock at reception.
#[test]
fn protection_during_sync_and_receive() {
    let mut r = Receiver::default();
    r.write(0, 1, !0).unwrap();
    r.write(0, 0x37fdd, !0).unwrap();
    assert_eq!(r.read(0), 0x7dd);
    r.write(0, 3, 3).unwrap();
    r.write(0, 0, !3).unwrap();
    assert_eq!(r.read(0), 0x1b);
}

// RM0390 §27.5.7 Fig. 350 and RM0433 §52.5.7 Figs. 681–682.
// The first unbuffered subframe raises OVR, before its partner arrives.
#[test]
fn packed_overrun_and_stereo_alignment() {
    for stereo in [0, 8] {
        let mut r = locked(32 | stereo);
        r.write(4, 8, !0).unwrap();
        let sample = |r: &mut Receiver, n: u32| {
            let pre = match n {
                0 => 0xe8,
                _ if n.is_multiple_of(2) => 0xe2,
                _ => 0xe4,
            };
            frame(r, pre, (0x1200 + n) << 8 | 0xab);
        };
        for n in 0..4 {
            sample(&mut r, n);
            assert!(!r.irq());
        }
        sample(&mut r, 4);
        assert!(r.irq());
        assert_eq!(r.read(16), 0x1200_1201);
        assert_eq!(r.read(16), 0x1202_1203);
        let mut r: Receiver = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        assert!(r.valid());
        sample(&mut r, 5);
        assert!(!r.data_dma());
        sample(&mut r, 6);
        if stereo != 0 {
            assert!(!r.data_dma());
            sample(&mut r, 7);
            assert_eq!(r.read(16), 0x1206_1207);
        } else {
            assert_eq!(r.read(16), 0x1205_1206);
        }
        assert!(r.irq());
        r.write(12, 8, !0).unwrap();
        assert!(!r.irq());
    }
}

// RM0390 §27.5.3 and RM0433 §§52.3, 52.5.3. The B preamble precedes the payload.
#[test]
fn block_interrupt_precedes_payload() {
    for receive in [true, false] {
        let mut r = if receive {
            locked(0)
        } else {
            let mut r = Receiver::default();
            r.write(0, 5, !0).unwrap();
            frame(&mut r, 0xe2, 0);
            r
        };
        r.write(4, 16, !0).unwrap();
        for i in (0..8).rev() {
            assert!(!r.irq());
            r.symbol(0, 0xe8 & (1 << i) != 0, 8);
        }
        assert!(r.irq());
        assert!(!r.data_dma());
        r.write(12, 16, !0).unwrap();
        r.write(0, 7, !0).unwrap();
        let mut r: Receiver = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        for n in 0..28 {
            let level = n % 2 == 0;
            r.symbol(0, level, 8);
            r.symbol(0, level, 8);
        }
        assert!(!r.irq());
        assert_eq!(r.data_dma(), receive);
    }
}

// RM0390 §27.3.8 and RM0433 §52.3.9. A B marker replaces M only every 192 frames.
// The last preamble bit decides whether the receiver stops, before a new payload.
#[test]
fn misplaced_preamble_stops_before_payload() {
    for (index, invalid) in [(1, 0xe8), (1, 0xe2), (2, 0xe8), (2, 0xe4), (384, 0xe2)] {
        let mut r = locked(0);
        for n in 0..index {
            frame(
                &mut r,
                if n == 0 {
                    0xe8
                } else if n % 2 == 0 {
                    0xe2
                } else {
                    0xe4
                },
                3,
            );
            assert!(r.data_dma());
            r.read(16);
        }
        r.write(12, 16, !0).unwrap();
        r.write(4, 64, !0).unwrap();
        for i in (0..8).rev() {
            assert!(!r.irq());
            r.symbol(0, invalid & (1 << i) != 0, 8);
        }
        assert!(r.irq(), "index {index}, preamble {invalid:x}");
        assert_eq!(r.read(8) & 0x1d1, 64);
        let mut r: Receiver = serde_json::from_slice(&serde_json::to_vec(&r).unwrap()).unwrap();
        assert!(r.valid());
        frame(&mut r, 0xe8, 0x123);
        assert!(!r.data_dma());
        r.idle(8192);
        assert_eq!(r.read(8) & 0x1c0, 64);
        r.write(0, 0, !0).unwrap();
        assert!(!r.irq());
        r.write(0, 7, !0).unwrap();
        frame(&mut r, 0xe2, 0);
        frame(&mut r, 0xe4, 0);
        frame(&mut r, 0xe8, 0x456);
        assert_eq!(r.read(16) & 0xffffff, 0x456);
    }
}

struct Edges {
    r: Receiver,
    t: u64,
    level: bool,
}
impl Edges {
    fn send(&mut self, widths: impl IntoIterator<Item = u64>) {
        for width in widths {
            self.t += width;
            self.level = !self.level;
            self.r.transition(0, self.level, mimop::time::Tick(self.t));
        }
    }
    fn acquired() -> Self {
        let mut r = Receiver::default();
        r.write(0, 7, !0).unwrap();
        r.write(4, 64, !0).unwrap();
        r.kernel(mimop::time::Tick(0), (1, 1));
        let mut s = Self {
            r,
            t: 0,
            level: false,
        };
        s.send([1]);
        s.send([8, 24].into_iter().cycle().take(70));
        s.send([24, 24, 8, 8]);
        s.send([16; 28]);
        s.send([24, 16, 8, 16]);
        s.send([16; 28]);
        assert_eq!(s.r.read(8), 80 << 16 | 32);
        s
    }
}

// RM0433 §§52.3.3–5, Fig. 675 and RM0390 §27.3.2. Neither boundary is a valid code.
#[test]
fn jitter_thresholds_and_framing_irq() {
    for width in [10, 11, 12, 19, 20, 21] {
        for in_preamble in [true, false] {
            let mut s = Edges::acquired();
            if !in_preamble {
                s.send([24, 8, 8, 24]);
            }
            let mut restored: Receiver =
                serde_json::from_slice(&serde_json::to_vec(&s.r).unwrap()).unwrap();
            restored.sync(mimop::time::Tick(s.t + width - 1));
            assert!(!restored.irq());
            s.r = restored;
            s.send([width]);
            let error = if in_preamble {
                width <= 20
            } else {
                matches!(width, 11 | 20 | 21)
            };
            assert_eq!(s.r.irq(), error, "width {width} preamble {in_preamble}");
            assert_eq!(s.r.next_event().is_none(), error);
        }
    }
}

// RM0433 Fig. 677 and RM0390 §27.3.4. Fine thresholds update once per frame.
// Add one kernel clock per UI and alternate one-clock errors with opposite signs.
#[test]
fn jitter_fine_tracking() {
    let mut s = Edges::acquired();
    s.send([28, 8, 10, 26]);
    s.send([19, 17].into_iter().cycle().take(28));
    assert_eq!(s.r.read(16) & 0xffffff, 0);
    s.send([28, 17, 10, 17]);
    s.send([19, 17, 19]);
    assert_eq!(s.r.read(24), 12 << 16 | 20);
    assert_eq!(s.r.read(8) >> 16, 80);
    s.send([17]);
    assert_eq!(s.r.read(24), 13 << 16 | 22);
    assert_eq!(s.r.read(8) >> 16, 91);
    assert!(!s.r.irq());
}
