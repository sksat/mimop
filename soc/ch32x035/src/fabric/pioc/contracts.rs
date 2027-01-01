use super::*;
fn issue(p: &mut Pioc, op: u16, pins: u8) -> Result<(), String> {
    let mut ram = [0; 20480];
    let i = 0x4000 + 2 * p.pc.max(1) as usize;
    ram[i..i + 2].copy_from_slice(&op.to_le_bytes());
    p.step(&ram, pins)
}

// CHRISC8B §§2–3, PIOC §§3.1–3.3, 5.6. A taken transfer always flushes the pipeline.
#[test]
fn pages_and_cycles() {
    for (pc, op, target) in [
        (1, 0x6002, 2),
        (1, 0x7002, 2),
        (0x401, 0x3002, 0x402),
        (0x501, 0x8002, 0x502),
        (1, 0x1002, 2),
        (1, 0x18, 2),
        (1, 0x5020, 3),
    ] {
        let mut p = Pioc {
            pc,
            ..Default::default()
        };
        if op == 0x1002 {
            p.acc = 2;
        }
        issue(&mut p, op, 0).unwrap();
        assert_eq!((p.pc, p.stall), (target, true), "{op:x}");
        issue(&mut p, 4, 0).unwrap();
        assert_eq!((p.pc, p.stall), (target, false));
    }
}

// PIOC §§3.3, 5.5 and CHRISC8B §2. POPAS restores only A, C and Z.
#[test]
fn stack_status() {
    let mut p = Pioc::default();
    for i in 0..6 {
        p.acc = i;
        p.write(3, 5).unwrap();
        issue(&mut p, 0x20, 0).unwrap();
        assert_eq!(p.read(3, 0).unwrap(), 21);
    }
    assert!(issue(&mut p, 0x20, 0).is_err());
    p.write(3, 42).unwrap();
    for i in (0..6).rev() {
        issue(&mut p, 0x24, 0).unwrap();
        assert_eq!((p.acc, p.sfr[3]), (i, 47));
    }
    assert_eq!(p.read(3, 0).unwrap(), 47);
    assert!(issue(&mut p, 0x24, 0).is_err());
}

// PIOC §§3.5, 5.4, 5.8, 5.14–16.
#[test]
fn sampling_and_latches() {
    let mut p = Pioc::default();
    p.write(12, 32).unwrap();
    issue(&mut p, 0x1e, 1).unwrap();
    assert_eq!(p.sfr[3], 0);
    issue(&mut p, 0x1e, 0).unwrap();
    assert_eq!(p.sfr[3], 1);
    for op in [0x13, 0x12, 0x12] {
        issue(&mut p, op, 0).unwrap();
    }
    assert_eq!(p.pc, 5);
    issue(&mut p, 0x1008, 1).unwrap();
    assert_eq!(p.edges, 0);
    p.sfr[9] = 30;
    p.sfr[28] = 32;
    issue(&mut p, 0x201, 1).unwrap();
    assert_eq!((p.sfr[9], p.sfr[28]), (31, 0));
    p.sfr[28] = 32;
    issue(&mut p, 0x581e, 1).unwrap();
    assert_eq!(p.sfr[28], 0);
}

// PIOC §§3.5, 5.8 and 5.16. An edge belongs to the selected input sample.
#[test]
fn delayed_edge() {
    let mut p = Pioc::default();
    p.write(12, 32).unwrap();
    issue(&mut p, 0x13, 1).unwrap();
    assert_eq!(p.pc, 1);
    issue(&mut p, 0x13, 1).unwrap();
    assert_eq!((p.pc, p.edges), (2, 0));
    issue(&mut p, 0x12, 0).unwrap();
    assert_eq!(p.pc, 2);
    issue(&mut p, 0x12, 0).unwrap();
    assert_eq!(p.pc, 3);
}

// PIOC §§4–5, 5.11–17. The hart writes after the eMCU on the same clock.
#[test]
fn host_view() {
    let mut f = Fabric::default();
    f.pioc.sfr[3] = 47;
    f.pioc.sfr[6] = 48;
    assert_eq!(f.pioc_access(0, 4, None).unwrap(), 0);
    assert_eq!(f.pioc_access(6, 1, None).unwrap(), 48);
    f.pioc.sfr[3] = 2;
    assert_eq!(f.pioc_access(6, 1, None).unwrap(), 16);
    f.pioc_access(8, 4, Some(0xff)).unwrap();
    f.pioc_access(12, 4, Some(0xe0)).unwrap();
    f.pioc.acc = 45;
    f.ram[0x4002..0x4004].copy_from_slice(&0x1020u16.to_le_bytes());
    f.pioc_event().unwrap();
    f.pioc_access(32, 1, Some(77)).unwrap();
    assert_eq!(f.pioc.data[0], 77);
    f.pioc_access(28, 1, Some(2)).unwrap();
    assert_eq!(
        (f.pioc.data[0], f.pioc.sfr[3], f.pioc.read(12, 0).unwrap()),
        (0, 2, 16)
    );
}
// PIOC §§3.5, 5.15–16. A change to TX_O0 queues the next bit.
#[test]
fn tail_and_double_buffer() {
    let mut p = Pioc::default();
    p.write(12, 128).unwrap();
    p.write(8, 15).unwrap();
    for i in 0..32 {
        p.codec(0);
        if i == 1 {
            p.write(8, 143).unwrap();
        }
        assert_eq!(p.output() == 1, if i < 16 { i < 4 } else { i < 28 });
        assert_eq!(p.tail(), i % 16 >= 12);
        assert_eq!(p.read(12, 0).unwrap() & 15, (i % 16) / 8);
    }
    p.write(8, 0).unwrap();
    assert!(p.tail());
    assert_eq!(p.codec_phase, 0);
}

// CHRISC8B §§2–3. Exercise both destinations with C and Z initially set.
#[test]
fn alu_flags_and_skips() {
    for (op, value, flags, skip) in [
        (2, 255, 1, false),
        (4, 0, 5, false),
        (5, 254, 1, false),
        (6, 0, 5, true),
        (7, 254, 5, false),
        (8, 255, 5, false),
        (9, 1, 1, false),
        (10, 255, 1, false),
        (11, 254, 1, false),
        (12, 0, 5, false),
        (13, 254, 0, false),
        (14, 255, 5, false),
        (15, 255, 5, false),
    ] {
        for dest in [0, 4096] {
            let mut p = Pioc {
                acc: 1,
                ..Default::default()
            };
            p.data[0] = 255;
            p.sfr[3] = 5;
            issue(&mut p, op << 8 | dest | 32, 0).unwrap();
            assert_eq!(
                (p.acc, p.data[0]),
                if dest == 0 { (value, 255) } else { (1, value) }
            );
            assert_eq!((p.sfr[3], p.stall), (flags, skip));
        }
    }
    for (op, value, flags) in [
        (0x2800, 0, 1),
        (0x2900, 0, 5),
        (0x2a80, 129, 1),
        (0x2b01, 0, 5),
        (0x2cff, 0, 5),
        (0x2d00, 255, 1),
        (0x2eff, 1, 5),
        (0x2f01, 1, 4),
    ] {
        let mut p = Pioc {
            acc: 1,
            ..Default::default()
        };
        p.sfr[3] = 1;
        issue(&mut p, op, 0).unwrap();
        assert_eq!((p.acc, p.sfr[3], p.stall), (value, flags, false));
    }
}

// PIOC §§3.2–5.4. The clock gate transfers ownership even during sleep.
#[test]
fn rom_and_reset() {
    let mut f = Fabric::default();
    f.access(SRAM + 0x4000, 2, Some(0xffff)).unwrap();
    f.pioc_access(28, 1, Some(1)).unwrap();
    assert!(f.access(SRAM + 0x4000, 2, None).is_err());
    assert!(f.quiet_access(SRAM + 0x4000, 2, Some(0)).is_none());
    for op in 12..=15 {
        let mut p = Pioc::default();
        issue(&mut p, op, 0).unwrap();
        assert!(p.sleeping);
    }
    f.pioc.sfr[3] = 47;
    f.pioc.sfr[4] = 45;
    f.pioc.decoded = true;
    f.reset().unwrap();
    assert_eq!(f.pioc_access(11, 1, None).unwrap() & 64, 64);
    assert_eq!((f.pioc.sfr[3], f.pioc.sfr[4]), (10, 45));
    assert_eq!(f.access(SRAM + 0x4000, 2, None).unwrap(), 0xffff);
}

// PIOC §§3.3–6 and CHRISC8B §§2–3. Stack data and return forms share six slots.
#[test]
fn returns_and_indirect_pair() {
    for (op, flags, a) in [
        (0x30, 1, 33),
        (0x34, 5, 33),
        (0x38, 1, 33),
        (0x2042, 1, 66),
        (0x2142, 1, 66),
    ] {
        let mut p = Pioc {
            acc: 33,
            ..Default::default()
        };
        p.sfr[3] = if op == 0x2142 { 5 } else { 1 };
        issue(&mut p, 0x7050, 0).unwrap();
        issue(&mut p, 0, 0).unwrap();
        issue(&mut p, op, 0).unwrap();
        assert_eq!((p.acc, p.sfr[3], p.stall, p.pc), (a, flags, true, 2));
    }
    let mut p = Pioc::default();
    for op in [0x2421, 0x28, 0x2420, 0x2634, 0x201, 0x2c, 0x1001] {
        issue(&mut p, op, 0).unwrap();
        assert!(!p.stall);
    }
    assert_eq!((p.sfr[9], p.acc, p.data[0], p.data[1]), (34, 52, 52, 52));
}

// PIOC §§3.5–6 and 5.8. Each level wait holds PC until its own condition changes.
#[test]
fn waits_and_bit_routes() {
    for (op, blocked, ready) in [(0x15, 1, 2), (0x16, 1, 0), (0x17, 0, 1)] {
        let mut p = Pioc::default();
        issue(&mut p, op, blocked).unwrap();
        assert_eq!(p.pc, 1);
        issue(&mut p, op, ready).unwrap();
        assert_eq!((p.pc, p.stall), (2, false));
    }
    let mut p = Pioc::default();
    p.sfr[28] = 64;
    issue(&mut p, 0x10, 0).unwrap();
    assert_eq!(p.pc, 1);
    p.sfr[28] = 0;
    issue(&mut p, 0x10, 0).unwrap();
    assert_eq!(p.pc, 2);
    for op in [0x1f, 0x1c, 0x1e, 0x1c] {
        let old = p.sfr[3];
        issue(&mut p, op, 3).unwrap();
        assert_eq!(p.sfr[3], old ^ 1);
    }
    for op in [0x22ff, 0x88, 0x90, 0x98, 0xd0, 0xd9, 0xf0, 0xf9, 0xa0] {
        issue(&mut p, op, 3).unwrap();
    }
    assert_eq!((p.sfr[8], p.sfr[11], p.sfr[31], p.sfr[3]), (128, 3, 3, 1));
}

// PIOC §5. Each host-visible byte lane must respect its own access mask.
#[test]
fn host_masks() {
    let mut f = Fabric::default();
    for r in 0..=12 {
        let before = f.pioc_access(r, 1, None).unwrap();
        f.pioc_access(r, 1, Some(255)).unwrap();
        let value = f.pioc_access(r, 1, None).unwrap();
        assert_eq!(
            value,
            match r {
                8 => 255,
                12 => 0xe0,
                _ => before,
            }
        );
    }
    for r in 31..64 {
        f.pioc_access(r, 1, Some(255)).unwrap();
        assert_eq!(f.pioc_access(r, 1, None).unwrap(), 255);
    }
    f.pioc.write(29, 0x75).unwrap();
    assert_eq!(f.pioc.sfr[28], 64);
    f.pioc.write(28, 128).unwrap();
    f.pioc_access(29, 1, Some(0)).unwrap();
    assert_eq!(f.pioc.sfr[28], 64);
    assert_eq!(f.pioc_access(29, 1, None).unwrap(), 0x75);
    assert_eq!(f.pioc.sfr[28], 0);
}
