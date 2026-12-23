mod common;
use common::*;
use essiun_core::{state::SaveState, time::Tick};
use essiun_stm32h743::{Part, system::Stm32h743System as System};
const H: u32 = 0x48021400;
#[test]
fn clocks() {
    let mut b = Bus::with_part(Part::H753, None, false);
    assert_eq!(r(&mut b, H + 36), 0);
    w(&mut b, R + 0xdc, 32);
    assert!(b.read8(&(), H).is_err());
    assert!(b.write16(&(), H + 4, 1).is_err());
    w(&mut b, H, 0x40084);
    w(&mut b, H + 8, 256);
    assert_eq!(b.next_event(), Some(Tick(50)));
    b.sync(Tick(10));
    w(&mut b, R + 24, 8);
    assert_eq!(b.next_event(), Some(Tick(90)));
    b.sync(Tick(89));
    assert_eq!(r(&mut b, H + 36), 8);
    b.sync(Tick(90));
    assert_eq!(r(&mut b, H + 12), 0xe3b0c442);
    w(&mut b, R + 0x84, 32);
    w(&mut b, R + 0x84, 0);
    assert_eq!(r(&mut b, H + 36), 1);
}
#[test]
fn dma_irq() {
    for i in 0..2 {
        let mut s = program_on(System::with_part(Part::H753, None), &[0xe7fe]);
        s.bus_mut().load_flash(96 * 4, &0x08000201u32.to_le_bytes());
        s.bus_mut().load_flash(0x200, &0xe7feu16.to_le_bytes());
        s.cpu_write32(0xe000e108, 1 << 16).unwrap();
        let c = 0x40020010 + i * 1024;
        for (a, v) in [
            (R + 0xdc, 32),
            (R + 0xd8, 3),
            (H + 32, 2),
            (0x40020800 + i * 32, 78),
            (c + 4, 17),
            (c + 8, H + 4),
            (c + 12, 0x24000000),
            (c, 0x5441),
            (H, 12),
        ] {
            s.cpu_write32(a, v).unwrap()
        }
        assert_eq!(s.cpu_read32(H + 36), Ok(12));
        let mut copy = s.fork().unwrap();
        s.run_until(Tick(140));
        for _ in 0..140 {
            assert!(copy.step_one())
        }
        assert_eq!(s.save_state().unwrap(), copy.save_state().unwrap());
        assert!(s.bus().irq_line(80));
        assert_eq!(s.snapshot().scs.icsr & 511, 96);
        assert_eq!(s.cpu_read32(H + 36), Ok(3));
    }
}
#[test]
fn sleep_and_stop() {
    use essiun_stm32h743::{gpio::PortId, sleep::PowerState};
    for (deep, lpen) in [(false, true), (false, false), (true, true)] {
        let mut s = program_on(System::with_part(Part::H753, None), &[0xbf30, 0xe7fe]);
        for (a, v) in [
            (R + 0xe0, 1),
            (0x58020000, 0),
            (0x58000000, 1),
            (0x58000080, 1),
            (0xe000e100, 64),
            (0xe000ed10, u32::from(deep) * 4),
            (R + 0xdc, 32),
            (R + 0x104, u32::from(lpen) * 32),
            (H + 32, 2),
            (H, 4),
            (H + 8, 256),
        ] {
            s.cpu_write32(a, v).unwrap()
        }
        s.run_until(Tick(100));
        assert_eq!(
            s.snapshot().power,
            if deep {
                PowerState::Stop
            } else {
                PowerState::Sleep
            }
        );
        assert_eq!(s.bus().irq_line(80), lpen && !deep);
        let mut copy = s.fork().unwrap();
        copy.bus_mut()
            .gpio_mut(PortId::A)
            .set_external(0, Some(true));
        copy.run_until(Tick(120));
        assert_eq!(copy.bus().irq_line(80), lpen && !deep);
        copy.run_until(Tick(200));
        assert!(copy.bus().irq_line(80));
    }
}
#[test]
fn invalid_context() {
    let mut b = Bus::with_part(Part::H753, None, false);
    w(&mut b, R + 0xdc, 32);
    w(&mut b, H, 4);
    w(&mut b, H + 248, 7);
    halt(&mut b, "HASH unsupported CSR");
}
#[test]
fn subword_bus_fault() {
    for op in [0x7808, 0x8008] {
        let mut s = program_on(System::with_part(Part::H753, None), &[op]);
        s.cpu_mut().r[1] = H + 4;
        s.cpu_write32(0xe000_ed24, 1 << 17).unwrap();
        assert!(s.step_one());
        assert_eq!(s.snapshot().scs.icsr & 511, 5);
        assert_ne!(s.snapshot().scs.cfsr & 512, 0);
    }
}

#[test]
fn hubris_sha256() {
    let mut b = Bus::with_part(Part::H753, None, false);
    w(&mut b, R + 0xdc, 32);
    assert_eq!(r(&mut b, H + 36) & 8, 0);
    // drv/stm32h7-hash sets INIT twice around NBLW and uses DCIE only for finalize.
    w(&mut b, H, 0x400a4);
    w(&mut b, H + 8, 0);
    w(&mut b, H, 0x400a4);
    w(&mut b, H + 32, 0);
    for base in [0u8, 64] {
        assert_eq!(r(&mut b, H + 36) & 8, 0);
        for i in (base..base + 64).step_by(4) {
            w(&mut b, H + 4, u32::from_le_bytes([i, i + 1, i + 2, i + 3]));
        }
    }
    w(&mut b, H + 32, 2);
    assert_eq!(r(&mut b, H + 36) & 8, 0);
    w(&mut b, H + 8, 256);
    assert_eq!(r(&mut b, H + 36) & 8, 8);
    assert!(!b.irq_line(80));
    b.sync(Tick(500));
    assert_eq!(r(&mut b, H + 36) & 8, 0);
    assert!(b.irq_line(80));
    assert_eq!(r(&mut b, H + 36) & 2, 2);
    w(&mut b, H + 32, 0);
    assert!(!b.irq_line(80));
    let digest: Vec<_> = (0..8)
        .flat_map(|i| r(&mut b, H + 0x310 + 4 * i).to_be_bytes())
        .collect();
    assert_eq!(
        digest,
        [
            71, 31, 185, 67, 170, 35, 197, 17, 246, 247, 47, 141, 22, 82, 217, 200, 128, 207, 163,
            146, 173, 128, 80, 49, 32, 84, 119, 3, 229, 106, 43, 229
        ]
    );
}

#[test]
fn hash_dma_packs_byte_buffer() {
    let mut s = program_on(System::with_part(Part::H753, None), &[0xe7fe]);
    let d = 0x40020010;
    for (a, v) in [
        (R + 0xdc, 32),
        (R + 0xd8, 3),
        (H, 0x400a4),
        (0x24000000, 0x63626100),
        (0x40020800, 78),
        (d + 4, 1),
        (d + 8, H + 4),
        (d + 12, 0x24000001),
        (d + 20, 7),
        (d, 0x31455),
        (H + 8, 24),
        (H, 0x400a8),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    assert_eq!(s.cpu_read32(H + 12), Ok(0xba7816bf));
}

// RM0433 §36.6.4: a digest read while busy stalls until the calculation has
// completed, so the guest gets the digest and then DCIS, never an unfinished
// value. The stall itself takes no ticks, as for every other wait state.
#[test]
fn digest_read_while_busy_completes_before_the_next_instruction() {
    // str r0,[r1,#8] (DCAL); ldr r2,[r1,#12]; nop; b .
    let mut s = program_on(
        System::with_part(Part::H753, None),
        &[0x6088, 0x68ca, 0xbf00, 0xe7fe],
    );
    s.bus_mut().load_flash(96 * 4, &0x08000201u32.to_le_bytes());
    // Handler: ldr r3,[r1,#36]; b .
    s.bus_mut().load_flash(0x200, &0xe7fe6a4bu32.to_le_bytes());
    for (a, v) in [
        (0xe000e108, 1 << 16),
        (R + 0xdc, 32),
        (H + 32, 2),
        (H, 0x40084),
    ] {
        s.cpu_write32(a, v).unwrap()
    }
    s.cpu_mut().r[0] = 256;
    s.cpu_mut().r[1] = H;
    let mut started = s.fork().unwrap();
    assert!(started.step_one());
    assert!(!started.bus().irq_line(80));
    assert_eq!(started.cpu_read32(H + 36), Ok(8));

    let mut stepped = s.fork().unwrap();
    s.run_until(Tick(4));
    while stepped.current_tick() < Tick(4) {
        assert!(stepped.step_one())
    }
    assert_eq!(s.save_state().unwrap(), stepped.save_state().unwrap());
    assert_eq!(s.cpu_mut().r[2], 0xe3b0c442);
    assert_eq!(s.snapshot().scs.icsr & 511, 96);
    assert_eq!(s.cpu_mut().r[3], 3);
}
