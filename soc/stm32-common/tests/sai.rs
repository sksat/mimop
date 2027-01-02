// RM0390 §28.5, RM0351 §43.5, RM0433 §§51.4.4–9 and 51.6.
use mimop::time::Tick;
use mimop_stm32_common::ip::{sai::Sai, spdifrx::Receiver};
#[test]
fn tdm_synchronized_blocks() {
    let mut s = Sai::default();
    assert_eq!(s.read(24), 8);
    for base in [4, 36] {
        s.write(base + 8, 63, !0).unwrap();
        s.write(base + 12, 0x50000 | 3 << 8, !0).unwrap();
        s.write(base + 16, 9, !0).unwrap();
    }
    s.write(32, 0x9123, !0).unwrap();
    s.write(32, 0x4567, !0).unwrap();
    s.write(36, 0x30483, !0).unwrap();
    s.write(4, 0x30080, !0).unwrap();
    for t in 0..64 {
        let bit = s.clock(0, false, Tick(t));
        s.clock(1, bit.sd, Tick(t));
        if t == 28 {
            s = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
            assert!(s.valid());
        }
    }
    assert!(s.irq() && s.dma(0) && s.dma(1));
    assert_eq!(s.read(64), 0x9123);
    assert_eq!(s.read(64), 0x4567);
    assert!(!s.dma(1));
    s.clock(0, false, Tick(65));
    assert_eq!(s.read(24) & 1, 1);
    s.write(28, 1, !0).unwrap();
    assert_eq!(s.read(24) & 1, 0);
}

// RM0433 §51.4.12 Table 438 and §52.3.2. Recover standard preambles of both polarities.
#[test]
fn biphase_loopback() {
    let mut s = Sai::default();
    let mut r = Receiver::default();
    r.write(0, 3, !0).unwrap();
    s.write(4, 0x10044, !0).unwrap();
    for n in 0..385 {
        s.write(32, 0xabcd, !0).unwrap();
        for bit in 0..64 {
            r.symbol(0, s.clock(0, false, Tick(64 * n + bit)).sd, 8);
        }
    }
    assert_eq!(r.read(8) & 0x1ff, 0x31);
    assert_eq!(r.read(16), 0x1000abcd);
}

// RM0433 §51.4.11, Figure 659. The codec-ready bit gates the entire frame.
#[test]
fn ac97_not_ready() {
    let mut s = Sai::default();
    s.write(16, 0x1fff0000, !0).unwrap();
    s.write(4, 0x1008b, !0).unwrap();
    for t in 0..256 {
        s.clock(0, false, Tick(t));
    }
    assert_eq!(s.read(24) & 0x70010, 16);
}

// RM0433 Table 433 and §51.4.8. One kernel clock per bit, with two synchronous followers.
#[test]
fn cross_instance_sync() {
    use mimop_stm32_common::ip::sai::Fabric;
    let mut f = Fabric::default();
    for (i, base, mode) in [(0, 4, 0), (0, 36, 0x403), (1, 4, 0x803)] {
        f.gate(i, true);
        f.write(i, base + 8, 15, !0, Tick(0)).unwrap();
        f.write(i, base + 12, 65536, !0, Tick(0)).unwrap();
        f.write(i, base, 0x90080 | mode, !0, Tick(0)).unwrap();
    }
    f.write(0, 0, 16, !0, Tick(0)).unwrap();
    f.write(0, 32, 0x2345, !0, Tick(0)).unwrap();
    f.kernel(0, 0, (2, 3), true, Tick(0));
    f.sync(Tick(10));
    assert_eq!(f.read(1, 24) & 8, 0);
    f.sync(Tick(11));
    assert_ne!(f.read(1, 24) & 8, 0);
    assert_ne!(f.read(0, 56) & 8, 0);
    f.gate(0, false);
    assert_eq!(f.next_event(), None);
}

// RM0433 §51.4.10, Figure 657 and Tables 435–436. Discard two startup frames.
#[test]
fn pdm_pair() {
    let mut s = Sai::default();
    s.write(12, 0x2000f, !0).unwrap();
    s.write(16, 65536, !0).unwrap();
    s.write(68, 257, !0).unwrap();
    s.write(4, 0x90081, !0).unwrap();
    for t in 0..48 {
        let bit = t % 16;
        s.pdm_input(if bit % 2 == 0 {
            u8::from(0x92 & (128 >> (bit / 2)) != 0)
        } else {
            u8::from(0x6d & (128 >> (bit / 2)) != 0)
        });
        s.clock(0, false, Tick(t));
    }
    s.read(32);
    s.read(32);
    assert_eq!(s.read(32), 0x926d);
}

// RM0433 §51.3. Register availability is independent of a running kernel clock.
#[test]
fn pdm_instances() {
    use mimop_stm32_common::ip::sai::Fabric;
    for h7 in [true, false] {
        let mut f = Fabric::default();
        for i in 0..4 {
            f.gate(i, true);
            f.kernel(i, 0, (0, 0), h7, Tick(0));
            for off in [68, 72] {
                assert_eq!(
                    f.write(i, off, 1, !0, Tick(0)).is_ok(),
                    h7 && matches!(i, 0 | 3)
                );
            }
        }
    }
}

// RM0433 §51.4, Fig. 663, RM0390 §28 and RM0351 §43. G.711 endpoint codes.
#[test]
fn companding_forces_eight_wire_bits() {
    for (comp, linear, encoded, expanded) in [
        (2, 0, 0xff, 0),
        (2, 8191, 0x80, 8031),
        (2, 8192, 0, 16384 - 8031),
        (3, 0, 0xd5, 1),
        (3, 4095, 0xaa, 4032),
        (3, 4096, 0x2a, 8192 - 4032),
    ] {
        let mut s = Sai::default();
        for base in [4, 36] {
            s.write(base + 4, comp << 14 | 8192, !0).unwrap();
            s.write(base + 12, 65536, !0).unwrap();
            s.write(base, 0x100e0 | u32::from(base == 36), !0).unwrap();
            assert_eq!(s.read(base) & 224, 64);
        }
        s.write(32, linear, !0).unwrap();
        let mut code = 0;
        for t in 0..8 {
            let bit = s.clock(0, false, Tick(t)).sd;
            code = code * 2 + u32::from(bit);
            s.clock(1, bit, Tick(t));
        }
        assert_eq!(code, encoded);
        assert_eq!(s.read(64), expanded);
    }
}

// RM0433 §51.4, mute mode and Fig. 664. MUTE is latched at a frame boundary.
#[test]
fn mute_repeats_each_slot_and_interrupts_once() {
    let mut s = Sai::default();
    for base in [4, 36] {
        s.write(base + 8, 15, !0).unwrap();
        s.write(base + 12, 0x30100, !0).unwrap();
        s.write(base, 0x10040 | u32::from(base == 36), !0).unwrap();
    }
    for value in [2, 3, 4, 5] {
        s.write(32, value, !0).unwrap();
    }
    s.write(40, 2 << 7, !0).unwrap();
    s.write(52, 2, !0).unwrap();
    let mut out = 0u32;
    for t in 0..48 {
        if t == 4 {
            s.write(8, 96, !0).unwrap();
        }
        if t < 32 {
            out = (out << 1) | u32::from(s.clock(0, false, Tick(t)).sd);
        }
        s.clock(1, false, Tick(t));
        assert_eq!(s.irq(), t == 31);
        if t == 31 {
            s.write(60, 2, !0).unwrap();
        }
    }
    assert_eq!(out, 0x02030203);
    assert_eq!(s.read(24) >> 16, 0);
}

#[test]
fn release_inactive_slot() {
    let mut s = Sai::default();
    s.write(8, 16, !0).unwrap();
    s.write(12, 31, !0).unwrap();
    s.write(16, 0x10140, !0).unwrap();
    s.write(4, 0x10040, !0).unwrap();
    for t in 0..32 {
        assert_eq!(s.clock(0, false, Tick(t)).released, t >= 8);
    }
}

// RM0390 §§28.3.6 and 28.3.9. One 16-bit slot in a 64-bit frame.
#[test]
fn padding_after_the_last_slot() {
    for tristate in [false, true] {
        let mut s = Sai::default();
        for base in [4, 36] {
            s.write(base + 4, u32::from(tristate) << 4, !0).unwrap();
            s.write(base + 8, 63, !0).unwrap();
            s.write(base + 12, 1 << 16, !0).unwrap();
        }
        s.write(32, 0xffff, !0).unwrap();
        s.write(36, 0x10483, !0).unwrap();
        s.write(4, 0x10080, !0).unwrap();
        for t in 0..64 {
            let pins = s.clock(0, false, Tick(t));
            assert_eq!((pins.sd, pins.released), (t < 16, tristate && t >= 16));
            // Noise in the padding must not reach the receiver.
            s.clock(1, pins.sd || t >= 16, Tick(t));
        }
        assert_eq!(s.read(56) >> 16, 1);
        assert_eq!(s.read(64), 0xffff);
    }
}

// RM0390 §§28.3.6 and 28.3.13. MCLK needs a power of two from 8 on, other modes take any length.
#[test]
fn wrong_clock_configuration() {
    for (frame, mode, wrong) in [
        (48, 0, true),
        (64, 0, false),
        (48, 1 << 19, false),
        (48, 2, false),
    ] {
        let mut s = Sai::default();
        s.write(8, 0, !0).unwrap();
        s.write(12, frame - 1, !0).unwrap();
        s.write(16, 0x30100, !0).unwrap();
        s.write(20, 4, !0).unwrap();
        s.write(4, 0x10080 | mode, !0).unwrap();
        assert_eq!(s.read(4) & 0x10000 == 0, wrong, "{frame} {mode:x}");
        assert_eq!((s.read(24) & 4 != 0, s.irq()), (wrong, wrong));
        s.write(28, 4, !0).unwrap();
        assert!(!s.irq());
    }
}

// RM0433 §51.4.10. Two frames separate PDMDLY programming and the new sample.
#[test]
fn pdm_live_delay() {
    let mut s = Sai::default();
    for (o, v) in [(12, 0x2000f), (16, 65536), (68, 257), (4, 0x90081)] {
        s.write(o, v, !0).unwrap();
    }
    for frame in 0..6 {
        if frame == 3 {
            s.write(72, 1, !0).unwrap();
        }
        for n in 0..16 {
            s.pdm_input(u8::from(n == 0));
            s.clock(0, false, Tick(frame * 16 + n));
        }
        let word = s.read(32);
        if frame >= 2 {
            assert_eq!(word, if frame < 5 { 0x8000 } else { 0x4000 });
        }
    }
}

// RM0433 §§51.4.11–12, RM0390 §28 and RM0351 §43. The controller owns TAG bit 2.
#[test]
fn ac97_reserved_tag_bit() {
    let mut s = Sai::default();
    s.write(32, 0xffff, !0).unwrap();
    s.write(4, 0x10088, !0).unwrap();
    let mut tag = 0u16;
    for n in 0..16 {
        tag = tag << 1 | u16::from(s.clock(0, false, Tick(n)).sd);
    }
    assert_eq!(tag, 0xfffb);
}

// RM0433 §§51.4.12 and 51.6.2. Restart after underrun begins another IEC 60958 block.
#[test]
fn spdif_master_restart() {
    for mode in 0..4 {
        let mut s = Sai::default();
        let cfg = 4 | mode;
        s.write(4, 0x10000 | cfg, !0).unwrap();
        assert_eq!(s.read(4) & 3, 0);
        for n in 0..128 {
            s.clock(0, false, Tick(n));
        }
        assert_eq!(s.read(24) & 1, 1);
        s.write(4, cfg, !0).unwrap();
        s.write(28, 1, !0).unwrap();
        s.write(8, 8, !0).unwrap();
        s.write(32, 0x123456, !0).unwrap();
        s.write(4, 0x10000 | cfg, !0).unwrap();
        let mut pre = 0u8;
        for n in 128..136 {
            pre = pre << 1 | u8::from(s.clock(0, false, Tick(n)).sd);
        }
        assert!(matches!(pre, 0xe8 | 0x17));
    }
    let mut s = Sai::default();
    assert!(s.write(4, 0x10404, !0).is_err());
}
