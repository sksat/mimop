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
