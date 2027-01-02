mod common;
use common::*;
use mimop::{board::MmioPolicy, state::SaveState, time::Tick};
use mimop_cortex_m::v7m::bus::PollBus;
const A: u32 = 0x08040000;
const B: u32 = A + 0x100000;
const CR: u32 = F + 12;
const SR: u32 = F + 16;
const OPT: u32 = F + 24;
const EOP: u32 = 1 << 16;
const PGS: u32 = 1 << 18;
const WRP: u32 = 1 << 17;
const SHCSR: u32 = 0xe000ed24;

fn unlock(b: &mut Bus, f: u32) {
    w(b, f + 4, 0x45670123);
    w(b, f + 4, 0xcdef89ab);
    assert_eq!(r(b, f + 12) & 1, 0);
}
fn options(b: &mut Bus) {
    w(b, F + 8, 0x08192a3b);
    w(b, F + 8, 0x4c5d6e7f);
    assert_eq!(r(b, OPT), 0);
}
fn fill(b: &mut Bus, a: u32, v: u32) {
    for i in 0..8 {
        w(b, a + i * 4, v)
    }
}
fn start(b: &mut Bus, a: u32) {
    let f = if a == A { F } else { F + 256 };
    unlock(b, f);
    w(b, f + 12, 0x32);
    fill(b, a, 0x1234);
}
#[test]
fn keys_and_permanent_lock() {
    for key in [4, 8, 260] {
        for kind in 0..4 {
            let mut s = program(&[0xe7fe]);
            let b = s.bus_mut();
            let first = if key == 8 { 0x08192a3b } else { 0x45670123 };
            let second = if key == 8 { 0x4c5d6e7f } else { 0xcdef89ab };
            let reg = if key == 8 { OPT } else { F + key + 8 };
            let k = F + key;
            let result = match kind {
                0 => b.write32(&(), k, 1),
                1 => b.write8(&(), k, 0),
                2 => {
                    w(b, k, first);
                    b.write32(&(), reg, 0)
                }
                _ => {
                    w(b, k, first);
                    w(b, k, second);
                    b.write32(&(), k, first)
                }
            };
            assert!(result.is_err());
            assert_eq!(r(b, reg) & 1, 1);
            assert!(b.write32(&(), k, first).is_err());
            s.reset().unwrap();
            w(s.bus_mut(), k, first);
            w(s.bus_mut(), k, second);
        }
    }
}
#[test]
fn buffer_flags_and_force() {
    let mut b = bus();
    w(&mut b, A, 0);
    assert_eq!(r(&mut b, SR), PGS);
    unlock(&mut b, F);
    w(&mut b, CR, 0x32);
    w(&mut b, SR, 0);
    w(&mut b, A, 1);
    assert_eq!(r(&mut b, SR), PGS);
    w(&mut b, SR + 4, PGS);
    w(&mut b, A, 1);
    assert_eq!(r(&mut b, SR), 2);
    w(&mut b, A + 32, 2);
    assert_eq!(r(&mut b, SR), 1 << 21);
    w(&mut b, A, 0);
    assert_eq!(r(&mut b, SR), PGS | 1 << 21);
    w(&mut b, SR + 4, !0);
    w(&mut b, A, 0);
    w(&mut b, CR, 0x30);
    assert_eq!(r(&mut b, SR), 0);
    w(&mut b, CR, 0x32);
    w(&mut b, A + 4, !0);
    w(&mut b, CR, 0x72);
    assert_eq!(r(&mut b, SR), 0);
    b.write16(&(), A + 2, 0).unwrap();
    b.write8(&(), A + 3, 42).unwrap();
    assert_eq!(r(&mut b, SR), 2 | 1 << 19);
    w(&mut b, CR, 0x72);
    assert_eq!(r(&mut b, CR), 0x32);
    b.sync(Tick(6400));
    assert_eq!(r(&mut b, A), 0x2a00ffff);
    assert_eq!(r(&mut b, A + 4), !0);
}
#[test]
fn durations_queues_and_irq() {
    for (i, (word, sector, bank)) in [
        (290, 2000, 13),
        (180, 1800, 8),
        (130, 1100, 6),
        (100, 1000, 5),
    ]
    .into_iter()
    .enumerate()
    {
        let mut b = bus();
        unlock(&mut b, F);
        let p = (i as u32) << 4;
        w(&mut b, CR, p | 2 | EOP);
        fill(&mut b, A, 0);
        fill(&mut b, A + 32, 1);
        assert_eq!(r(&mut b, SR), 5);
        assert_eq!(b.peek(A, 4), None);
        assert_eq!(b.peek(B, 4), Some(!0));
        assert_eq!(b.next_event(), Some(Tick(word * 64)));
        b.sync(Tick(word * 64));
        assert!(b.irq_line(4));
        assert_eq!(r(&mut b, SR), 5 | EOP);
        w(&mut b, SR + 4, EOP);
        assert!(!b.irq_line(4));
        let t = word * 128;
        b.sync(Tick(t));
        assert_eq!(r(&mut b, A + 32), 1);
        w(&mut b, SR + 4, EOP);
        w(&mut b, CR, p | 0x284 | EOP);
        assert_eq!(r(&mut b, CR) & 128, 0);
        w(&mut b, CR, p | 0x8c | EOP);
        let end = t + sector * 64000;
        assert_eq!(b.next_event(), Some(Tick(end)));
        b.sync(Tick(end));
        assert!(b.irq_line(4));
        assert_eq!(b.next_event(), Some(Tick(end + bank * 64000000)));
        b.sync(Tick(end + bank * 64000000));
        assert_eq!(r(&mut b, A), !0);
    }
}
#[test]
fn ecc_reset_and_recovery() {
    let mut s = program(&[0xe7fe]);
    start(s.bus_mut(), B);
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(B), Ok(0x1234));
    let b = s.bus_mut();
    start(b, B);
    s.run_until(Tick(6400));
    let b = s.bus_mut();
    assert_eq!(r(b, B), 0x1234);
    fill(b, B, 0);
    s.reset().unwrap();
    let b = s.bus_mut();
    assert_eq!(r(b, CR + 256), 0x31);
    assert!(b.read32(&(), B + 4).is_err());
    assert_eq!(r(b, SR + 256), 1 << 26);
    assert_eq!(r(b, F + 0x160), 0x2000);
    assert_eq!(b.peek(B, 2), None);
    unlock(b, F + 256);
    w(b, CR + 256, 0x2b4);
    b.sync(Tick(64006400));
    assert_eq!(r(b, B), !0);
}
#[test]
fn wpsn_and_mass_erase() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    options(b);
    w(b, F + 0x13c, 0xfb);
    w(b, OPT, 2);
    assert_eq!(r(b, F + 28) & 1, 1);
    for f in [F, F + 256] {
        assert_eq!(r(b, f + 16) & 4, 4);
    }
    s.run_until(Tick(6400001));
    s.reset().unwrap();
    let b = s.bus_mut();
    assert_eq!(r(b, F + 0x138), 0xfb);
    start(b, B);
    assert_eq!(r(b, SR + 256), WRP);
    b.load_flash(0x140000, &[0; 4]);
    b.load_flash(0x100000, &[0; 4]);
    w(b, SR + 260, WRP);
    w(b, CR + 256, 0x2b4);
    assert_eq!(r(b, SR + 256), WRP);
    unlock(b, F);
    options(b);
    w(b, OPT, 16);
    b.sync(Tick(326400001));
    assert_eq!(r(b, B), 0);
    assert_eq!(r(b, B - 0x40000), !0);
    assert_eq!(r(b, A - 0x40000), !0);
    assert_ne!(r(b, SR + 256) & WRP, 0);
}
#[test]
fn limits_and_unsupported() {
    let mut b = bus();
    start(&mut b, A);
    w(&mut b, CR, 2);
    op_limit(&mut b, "PSIZE");
    w(&mut b, F, 7);
    op_limit(&mut b, "WRHIGHFREQ");
    for (a, v) in [(CR, 128), (F + 0x50, 1)] {
        w(&mut b, a, v);
        halt(&mut b, "FLASH");
    }
    options(&mut b);
    w(&mut b, F + 32, 0x6aad0);
    w(&mut b, F + 44, 1);
    w(&mut b, OPT, 2);
    b.sync(Tick(7_000_000));
    assert_eq!(r(&mut b, F + 40), 1);
}
#[test]
fn busy_execution_and_restore() {
    for mpu in [false, true] {
        for a in [A, B] {
            let mut s = program(&[0x202a, 0xe7fe]);
            if mpu {
                s.cpu_write32(0xe000ed94, 5).unwrap();
            }
            let b = s.bus_mut();
            let f = if a == A { F } else { F + 256 };
            unlock(b, f);
            w(b, f + 12, 0x32);
            w(b, a, 0xe7fe2042);
            let mut copy = program(&[]);
            copy.restore_state(&s.save_state().unwrap()).unwrap();
            for sys in [&mut s, &mut copy] {
                w(sys.bus_mut(), f + 12, 0x72);
            }
            assert!(s.step_one());
            copy.run_until(Tick(1));
            assert_eq!(s.current_tick(), Tick(if a == A { 6401 } else { 1 }));
            assert!(s.save_state().unwrap() == copy.save_state().unwrap());
            copy.restore_state(&s.save_state().unwrap()).unwrap();
            copy.cpu_mut().set_pc(a);
            copy.run_until(Tick(6402));
            assert_eq!(copy.cpu().r[0], 0x42);
        }
    }
}
#[test]
fn vector_and_irq() {
    for a in [A, B] {
        let mut s = program(&[0xe7fe]);
        s.bus_mut().load_flash(80, &0x08100101u32.to_le_bytes());
        s.bus_mut().load_flash(0x100100, &0x2242u16.to_le_bytes());
        s.cpu_write32(0xe000e100, 16).unwrap();
        start(s.bus_mut(), a);
        s.cpu_write32(0xe000e200, 16).unwrap();
        let mut batch = s.fork().unwrap();
        assert!(s.step_one());
        batch.run_until(Tick(1));
        assert!(batch.save_state().unwrap() == s.save_state().unwrap());
        assert_eq!(s.cpu().r[2], 66);
        assert!(s.current_tick().0 >= 6401);
    }
    let mut s = program(&[0xe7fe]);
    s.cpu_write32(0xe000e100, 16).unwrap();
    start(s.bus_mut(), B);
    s.cpu_write32(CR + 256, 0x32 | EOP).unwrap();
    s.run_until(Tick(6401));
    assert_eq!(s.cpu().pc(), 0x08000202);
}
#[test]
fn imprecise_store() {
    for enabled in [false, true] {
        for masked in [false, true] {
            let mut s = program(&[0x6008, 0x2242]);
            s.set_mmio_policy(MmioPolicy::Lenient);
            s.cpu_write32(SHCSR, u32::from(enabled) << 17).unwrap();
            s.cpu_mut().faultmask = masked;
            s.cpu_mut().r[1] = F + 4;
            assert!(s.step_one());
            assert_eq!(s.cpu_read32(SHCSR + 4), Ok(1 << 10));
            if enabled {
                assert_eq!(s.cpu().pc(), 0x08000102);
                assert_ne!(s.cpu_read32(SHCSR).unwrap() & 1 << 14, 0);
            }
            if enabled && !masked {
                assert!(s.step_one());
                assert_eq!(s.cpu().pc(), 0x08000202);
                assert_ne!(s.cpu_read32(SHCSR).unwrap() & 2, 0);
            }
            if masked {
                assert_ne!(s.cpu_read32(SHCSR).unwrap() & (1 << 14), 0);
                s.cpu_write32(SHCSR, u32::from(enabled) << 17).unwrap();
                s.cpu_mut().faultmask = false;
                assert!(s.step_one());
                assert_eq!(s.cpu().r[2], 66);
            }
            if !enabled && !masked {
                assert_ne!(s.cpu_read32(SHCSR + 8).unwrap() & 1 << 30, 0);
            }
        }
    }
}
#[test]
fn dma_busy_read_waits_and_unarmed_program_sets_pgs() {
    for (src, dst) in [(A, 0x24000000), (0x24000000, B)] {
        let mut b = bus();
        start(&mut b, A);
        w(&mut b, R + 0xd8, 1);
        for (o, v) in [(4, 4), (8, src), (12, dst), (0, 0x691)] {
            w(&mut b, 0x40020010 + o, v);
        }
        assert_eq!(b.take_unsupported(), None);
        if src == A {
            assert_eq!(r(&mut b, 0x40020014), 4);
            b.sync(Tick(6400));
            assert_eq!(r(&mut b, dst), 0x1234);
        } else {
            assert_ne!(r(&mut b, SR + 256) & PGS, 0);
        }
        assert_eq!(r(&mut b, 0x40020014), 0);
    }
}

#[test]
fn ecc_cpu_faults_and_debug_repair() {
    use mimop::debug::DebugTarget;
    for fetch in [false, true] {
        let mut s = program(&[0x6801, 0xe7fe]);
        s.set_mmio_policy(MmioPolicy::Lenient);
        s.bus_mut().load_flash(0x140000, &[1; 32]);
        start(s.bus_mut(), B);
        s.reset().unwrap();
        s.cpu_write32(SHCSR, 1 << 17).unwrap();
        if fetch {
            s.cpu_mut().set_pc(B);
        } else {
            s.cpu_mut().r[0] = B;
        }
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(
            s.cpu_read32(SHCSR + 4),
            Ok(if fetch { 1 << 8 } else { 0x8200 })
        );
        if !fetch {
            assert_eq!(s.cpu_read32(0xe000ed38), Ok(B));
        }
        assert_eq!(s.lenient_mmio_warning_count(), 0);
        assert_eq!(s.write_memory(B, &[7, 8, 9, 10]), 4);
        assert_eq!(s.cpu_read32(B), Ok(0x0a090807));
    }
}
#[test]
fn stop_and_sleep() {
    for deep in [true, false] {
        let mut s = program(&[0xbf30]);
        s.cpu_write32(0xe000ed10, if deep { 4 } else { 0 }).unwrap();
        start(s.bus_mut(), B);
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.current_tick(), Tick(if deep { 6401 } else { 1 }));
    }
    let mut s = program(&[0xbf30]);
    s.cpu_write32(0xe000ed10, 4).unwrap();
    unlock(s.bus_mut(), F);
    w(s.bus_mut(), CR, 2);
    w(s.bus_mut(), A, 1);
    assert!(!s.step_one());
    assert!(s.halt_reason().unwrap().contains("WBNE"));
}
#[test]
fn backpressure_and_busy_data() {
    for erase in [false, true] {
        let mut s = program(&[0x6008, 0x6813, 0xe7fe]);
        let b = s.bus_mut();
        unlock(b, F + 256);
        let (addr, value, delay) = if erase {
            for _ in 0..2 {
                w(b, CR + 256, 0x2b4);
            }
            (CR + 256, 0x2b4, 64000000)
        } else {
            w(b, CR + 256, 0x32);
            fill(b, B, 7);
            fill(b, B + 32, 8);
            (B + 64, 9, 6400)
        };
        s.cpu_mut().r[..3].copy_from_slice(&[value, addr, B]);
        let mut c = s.fork().unwrap();
        assert!(s.step_one());
        c.run_until(Tick(1));
        assert_eq!(s.current_tick(), Tick(delay + 1));
        assert!(s.save_state().unwrap() == c.save_state().unwrap());
        assert!(s.step_one());
        assert_eq!(
            s.current_tick(),
            Tick(if erase { 3 * delay + 1 } else { 2 * delay + 1 })
        );
        assert_eq!(s.cpu().r[3], if erase { !0 } else { 7 });
    }
}
#[test]
fn cached_code_changes_after_erase() {
    let mut s = program(&[0xe7fe]);
    s.bus_mut().load_flash(0x140000, &0x202au16.to_le_bytes());
    s.cpu_mut().set_pc(B);
    s.run_until(Tick(1));
    assert_eq!(s.cpu().r[0], 42);
    let b = s.bus_mut();
    unlock(b, F + 256);
    w(b, CR + 256, 0x2b4);
    w(b, CR + 256, 0x32);
    fill(b, B, 0xe7fe2033);
    s.cpu_mut().set_pc(B);
    s.run_until(Tick(2));
    assert_eq!(s.cpu().r[0], 51);
    assert_eq!(s.current_tick(), Tick(64006402));
}

#[test]
fn combined_force_erase_and_relock() {
    let mut b = bus();
    unlock(&mut b, F);
    w(&mut b, CR, 0x32);
    w(&mut b, A, 0);
    w(&mut b, CR, 0x2f6);
    assert_eq!(b.next_event(), Some(Tick(6400)));
    b.sync(Tick(64006400));
    assert_eq!(r(&mut b, A), !0);
    w(&mut b, CR, 0x31);
    w(&mut b, CR, 0x32);
    assert_eq!(r(&mut b, CR), 0x31);
    unlock(&mut b, F);
    options(&mut b);
    w(&mut b, OPT, 16);
    assert_eq!(b.next_event(), None);
    w(&mut b, OPT, 1);
    w(&mut b, F + 60, 0);
    assert_eq!(r(&mut b, F + 60), 255);
}
#[test]
fn option_reset_discards_pending_wpsn() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    options(b);
    w(b, F + 60, 0xfe);
    w(b, OPT, 2);
    s.run_until(Tick(6400001));
    let b = s.bus_mut();
    w(b, F + 60, 0xff);
    w(b, F + 0x13c, 0xfb);
    w(b, OPT, 2);
    assert_eq!(r(b, F + 28) & 1, 1);
    s.reset().unwrap();
    let b = s.bus_mut();
    for (f, original) in [(F, 0xfe), (F + 256, 0xff)] {
        assert_eq!(r(b, f + 56), original);
        assert_eq!(r(b, f + 60), original);
        assert_eq!(r(b, f + 16), 0);
    }
    assert_eq!(r(b, F + 28) & 1, 0);
}

#[test]
fn option_start_without_changes_is_idle() {
    let mut b = bus();
    options(&mut b);
    for value in [0xff, 0xfe] {
        w(&mut b, F + 60, value);
        if value == 0xfe {
            w(&mut b, OPT, 2);
            b.sync(Tick(6400000));
        }
        w(&mut b, OPT, 2);
        assert_eq!(r(&mut b, F + 28) & 1, 0);
        assert_eq!(r(&mut b, SR) | r(&mut b, SR + 256), 0);
    }
}

#[test]
fn option_busy_blocks_registers_until_original_deadline() {
    let mut b = bus();
    for f in [F, F + 256] {
        unlock(&mut b, f);
    }
    options(&mut b);
    w(&mut b, F + 60, 0xfe);
    w(&mut b, OPT, 2);
    b.sync(Tick(3200000));
    for (reg, value) in [
        (F, 7),
        (CR + 256, 1),
        (F + 4, 0),
        (F + 60, 0xfc),
        (F + 0x13c, 0xfb),
        (OPT, 2),
        (OPT, 16),
        (OPT, 1),
    ] {
        let old = r(&mut b, reg);
        w(&mut b, reg, value);
        op_limit(&mut b, "OPT_BUSY");
        assert_eq!(r(&mut b, reg), old);
    }
    b.sync(Tick(6399999));
    assert_eq!(r(&mut b, F + 28) & 1, 1);
    b.sync(Tick(6400000));
    assert_eq!(r(&mut b, F + 28) & 1, 0);
    assert_eq!(r(&mut b, SR) | r(&mut b, SR + 256), 0);
    assert_eq!(r(&mut b, F + 56), 0xfe);
    assert_eq!(r(&mut b, F + 0x138), 0xff);
}

#[test]
fn option_commit_and_readback() {
    for reg in [32, 44, 52, 68] {
        let mut b = bus();
        options(&mut b);
        let value = r(&mut b, F + reg - 4);
        w(&mut b, F + reg, value);
        w(&mut b, F + 60, 0xfe);
        w(&mut b, OPT, 2);
        assert_eq!(b.take_unsupported(), None);
        b.sync(Tick(6399999));
        assert_eq!(r(&mut b, F + 56), 255);
        b.sync(Tick(6400000));
        assert_eq!(r(&mut b, F + 56), 254);
        assert_eq!(r(&mut b, SR), 0);
        // RM0433 §4.4.3 permits nonsecure software to set DMES, but not resize SCAR.
        let next = value ^ if reg == 52 { 1 << 31 } else { 256 };
        w(&mut b, F + reg, next);
        w(&mut b, OPT, 2);
        b.sync(Tick(12_800_000));
        assert_eq!(r(&mut b, F + reg - 4), next);
    }
}
#[test]
fn systick_and_probe_during_stall() {
    use mimop::bus::{AccessWidth, BusAccessKind};
    let mut s = program(&[0xbf00, 0x6801, 0xe7fe]);
    s.cpu_mut().r[0] = B;
    s.cpu_write32(0xe000e014, 63).unwrap();
    s.cpu_write32(0xe000e018, 0).unwrap();
    s.cpu_write32(0xe000e010, 7).unwrap();
    start(s.bus_mut(), B);
    s.bus()
        .probe(&(), B, AccessWidth::Word, BusAccessKind::Read)
        .unwrap();
    assert!(s.step_one());
    assert_eq!(s.current_tick(), Tick(1));
    let mut c = s.fork().unwrap();
    assert!(s.step_one());
    c.run_until(Tick(2));
    assert_eq!(s.current_tick(), Tick(6401));
    assert_eq!(s.cpu().r[1], 0x1234);
    assert!(s.save_state().unwrap() == c.save_state().unwrap());
    assert_ne!(s.cpu_read32(0xe000ed04).unwrap() & (1 << 26), 0);
}
#[test]
fn vector_from_other_bank_during_erase() {
    for (bank, vector) in [(F, 0x08100000), (F + 256, 0x08000000)] {
        let mut s = program(&[0xe7fe]);
        s.bus_mut().load_flash(
            (vector - 0x08000000 + 80) as usize,
            &(vector + 0x301u32).to_le_bytes(),
        );
        s.bus_mut().load_flash(
            (vector - 0x08000000 + 768) as usize,
            &0x2142u16.to_le_bytes(),
        );
        s.cpu_write32(0xe000ed08, vector).unwrap();
        s.cpu_write32(0xe000e100, 16).unwrap();
        unlock(s.bus_mut(), bank);
        w(s.bus_mut(), bank + 12, 0x2b4);
        s.cpu_write32(0xe000e200, 16).unwrap();
        assert!(s.step_one());
        assert_eq!(s.cpu().r[1], 66);
        assert_eq!(s.current_tick(), Tick(1));
    }
}

#[test]
fn h753_guest_store_time_and_clock_change() {
    use mimop_stm32h743::{Part, system::Stm32h743System};
    let mut s = program_on(
        Stm32h743System::with_part(Part::H753, None),
        &[0xbf00, 0xbf00, 0x6008, 0xe7fe],
    );
    let b = s.bus_mut();
    unlock(b, F + 256);
    w(b, CR + 256, 0x32);
    for i in 0..7 {
        w(b, B + i * 4, i);
    }
    s.cpu_mut().r[..2].copy_from_slice(&[7, B + 28]);
    let mut step = s.fork().unwrap();
    s.run_until(Tick(3));
    for _ in 0..3 {
        assert!(step.step_one());
    }
    assert!(s.save_state().unwrap() == step.save_state().unwrap());
    assert_eq!(s.bus().next_event(), Some(Tick(6402)));
    s.cpu_write32(R + 24, 8 << 8).unwrap();
    assert_eq!(s.sys_clk_hz(), 32000000);
    s.run_until(Tick(3200));
    let mut restored = s.fork().unwrap();
    for system in [&mut s, &mut restored] {
        system.run_until(Tick(6401));
        assert_eq!(system.cpu_read32(SR + 256), Ok(5));
        system.run_until(Tick(6402));
        assert_eq!(system.cpu_read32(SR + 256), Ok(EOP));
        for i in 0..8 {
            assert_eq!(system.cpu_read32(B + i * 4), Ok(i));
        }
    }
    assert!(s.save_state().unwrap() == restored.save_state().unwrap());
}

#[test]
fn ecc_first_address_and_loader_repair() {
    use mimop_cortex_m::v7m::elf::ElfTarget;
    let mut b = bus();
    b.load_flash(0x40000, &[0xf0; 64]);
    unlock(&mut b, F);
    w(&mut b, CR, 0x32 | 1 << 26);
    fill(&mut b, A, 0xaaaaaaaa);
    fill(&mut b, A + 32, 0xaaaaaaa0);
    b.sync(Tick(12800));
    for a in [A + 32, A] {
        assert!(b.read32(&(), a).is_err());
        assert!(b.irq_line(4));
        assert_eq!(r(&mut b, F + 0x60), 0x2001);
    }
    assert_eq!(b.memory_slice(A, 4), Some([0xa0; 4].as_slice()));
    w(&mut b, SR + 4, 1 << 26);
    assert!(!b.irq_line(4));
    assert_eq!(r(&mut b, F + 0x60), 0);
    b.load_segment(A + 31, A + 33, &[1, 2]).unwrap();
    assert_eq!(r(&mut b, A), 0xa0a0a0a0);
    assert_eq!(r(&mut b, A + 32), 0xa0a0a002);
}

const CCR: u32 = 0xe000_ed14;
const CFSR: u32 = 0xe000_ed28;
const BFAR: u32 = 0xe000_ed38;

#[test]
fn bfhfnmign_records_only_completed_accesses() {
    use mimop::bus::{AccessWidth, BusAccessKind};
    use mimop_cortex_m::v7m::cpu_bus::{AccessContext, CpuView};
    use mimop_stm32h743::{cpu::CpuState, scs::Scs};

    let mut b = bus();
    let mut scs = Scs::new();
    scs.write(CCR, 0x300).unwrap();
    let mut cpu = CpuState::default();
    cpu.reg.faultmask = true;
    let context = AccessContext::current::<true, _>(&cpu, &scs);
    let mut view = CpuView::<_, true, _>::new(&mut b, &mut scs, context);
    let hole = 0x3008_0000;
    for kind in [BusAccessKind::Read, BusAccessKind::Write] {
        view.probe(&(), hole, AccessWidth::Word, kind).unwrap();
        assert_eq!(view.scs.read(CFSR), Ok(0));
        assert_eq!(view.scs.read(BFAR), Ok(0));
    }
    assert_eq!(view.read32(&(), hole), Ok(0));
    assert_eq!(view.scs.read(CFSR), Ok(0x8200));
    assert_eq!(view.scs.read(BFAR), Ok(hole));
    view.scs.write(CFSR, 0x8200).unwrap();
    view.write32(&(), hole + 4, 42).unwrap();
    assert_eq!(view.scs.read(CFSR), Ok(0x8200));
    assert_eq!(view.scs.read(BFAR), Ok(hole + 4));
}

#[test]
fn bfhfnmign_transfers_and_restore() {
    for ecc in [false, true] {
        // STR CCR, LDM, STM, VLDR, VSTR, LDR, STR
        let mut s = program(&[
            0x603e, 0xc806, 0xc306, 0xed94, 0x0b00, 0xed83, 0x0b00, 0x682a, 0x602a,
        ]);
        if ecc {
            s.bus_mut().load_flash(0x140000, &[0x7f; 32]);
            start(s.bus_mut(), B);
            s.reset().unwrap();
        }
        let hole = 0x3008_0000;
        let src = if ecc { B } else { hole };
        s.cpu_write32(0xe000ed88, 0xf00000).unwrap();
        s.cpu_mut().faultmask = true;
        s.cpu_mut().r[..8].copy_from_slice(&[
            src,
            1,
            2,
            hole,
            src,
            if ecc { B + 1 } else { hole },
            0x300,
            CCR,
        ]);
        s.cpu_mut().s[..2].fill(1);
        let mut batch = program(&[]);
        batch.restore_state(&s.save_state().unwrap()).unwrap();
        for _ in 0..7 {
            assert!(s.step_one(), "{:?}", s.halt_reason());
        }
        batch.run_until(Tick(1));
        let state = batch.save_state().unwrap();
        batch = program(&[]);
        batch.restore_state(&state).unwrap();
        batch.run_until(Tick(7));
        assert!(s.save_state().unwrap() == batch.save_state().unwrap());
        let value = if ecc { 0x1234 } else { 0 };
        assert_eq!(
            &s.cpu().r[..4],
            &[src + 8, value, if ecc { 0x34000012 } else { 0 }, hole + 8]
        );
        assert_eq!(&s.cpu().s[..2], &[value; 2]);
        assert_eq!(s.cpu_read32(CFSR), Ok(0x8200));
        assert_eq!(s.cpu_read32(BFAR), Ok(if ecc { B + 4 } else { hole }));
        if ecc {
            assert_ne!(r(s.bus_mut(), SR + 256) & (1 << 26), 0);
            assert_eq!(r(s.bus_mut(), F + 0x160), 0x2000);
        }
    }
}
#[test]
fn bfhfnmign_limits() {
    for case in ["disabled", "fetch", "mpu", "unaligned", "vector", "normal"] {
        let mut s = program(&[0x6801]);
        s.bus_mut().load_flash(0x140000, &[1; 32]);
        start(s.bus_mut(), B);
        s.reset().unwrap();
        s.cpu_mut().faultmask = case != "normal";
        s.cpu_mut().r[0] = B;
        if case != "disabled" {
            s.cpu_write32(CCR, if case == "unaligned" { 0x308 } else { 0x300 })
                .unwrap();
        }
        match case {
            "fetch" => s.cpu_mut().set_pc(B),
            "unaligned" => s.cpu_mut().r[0] += 1,
            "mpu" => {
                s.cpu_write32(0xe000ed9c, B | 16).unwrap();
                s.cpu_write32(0xe000eda0, 9).unwrap();
                s.cpu_write32(0xe000ed94, 7).unwrap();
            }
            "vector" => {
                s.cpu_write32(0xe000ed08, B).unwrap();
                s.cpu_write32(0xe000ed04, 1 << 31).unwrap();
            }
            "normal" => {
                assert!(s.step_one());
                assert_eq!(s.cpu_read32(SHCSR + 4), Ok(0x8200));
                continue;
            }
            _ => (),
        }
        assert!(!s.step_one(), "{case}");
        assert!(
            s.halt_reason().unwrap().to_lowercase().contains("lock"),
            "{case} {:?}",
            s.halt_reason()
        );
    }
}

#[test]
fn bfhfnmign_handlers() {
    for nmi in [false, true] {
        let mut s = program(&[0x6801]);
        s.bus_mut().load_flash(0x200, &0x6802u16.to_le_bytes());
        s.cpu_mut().r[..3].copy_from_slice(&[0x30080000, 1, 2]);
        s.cpu_write32(CCR, 0x300).unwrap();
        if nmi {
            s.cpu_write32(0xe000ed04, 1 << 31).unwrap();
        } else {
            assert!(s.step_one());
        }
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.cpu().exception_number, if nmi { 2 } else { 3 });
        assert_eq!(s.cpu().r[2], 0);
        assert_eq!(s.cpu_read32(CFSR), Ok(0x8200));
        assert_eq!(s.cpu_read32(BFAR), Ok(0x3008_0000));
    }
}

#[test]
fn full_queue_stm() {
    // VSTMIA r0, {s0-s15} and STM.W r0, {r0-r12, lr} (SP and PC are forbidden).
    for (offset, fp) in [(0, true), (4, true), (8, false)] {
        let mut s = program(if fp {
            &[0xec80, 0x0a10]
        } else {
            &[0xe880, 0x5fff]
        });
        let b = s.bus_mut();
        start(b, B);
        fill(b, B + 32, 8);
        for i in 0..offset / 4 {
            w(b, B + 64 + i * 4, 9);
        }
        s.cpu_mut().r[0] = B + 64 + offset;
        let values = if fp {
            s.cpu_write32(0xe000ed88, 0xf00000).unwrap();
            for i in 0..16 {
                s.cpu_mut().s[i] = i as u32 + 1;
            }
            s.cpu().s[..16].to_vec()
        } else {
            let mut values = s.cpu().r[..13].to_vec();
            values.push(s.cpu().r[14]);
            values
        };
        let partial = offset == 4;
        let mut batch = s.fork().unwrap();
        assert!(s.step_one());
        batch.run_until(Tick(1));
        // A trailing partial word needs a free program slot too.
        let done = if partial { 3 } else { 2 };
        assert_eq!(s.current_tick(), Tick(done * 6400 + 1));
        let state = s.save_state().unwrap();
        let mut copy = s.fork().unwrap();
        assert!(state == batch.save_state().unwrap());
        assert!(state == copy.save_state().unwrap());
        for n in done + 1..=4 {
            assert_eq!(copy.bus().next_event(), Some(Tick(n * 6400)));
            copy.bus_mut().sync(Tick(n * 6400));
        }
        assert_eq!(
            r(copy.bus_mut(), SR + 256),
            EOP | if partial { 2 } else { 0 }
        );
        if partial {
            assert_eq!(r(copy.bus_mut(), B + 64), 9);
            assert_eq!(r(copy.bus_mut(), B + 128), !0);
            w(copy.bus_mut(), CR + 256, 0x72);
            copy.bus_mut().sync(Tick(5 * 6400));
        }
        for (i, v) in values.into_iter().enumerate() {
            assert_eq!(r(copy.bus_mut(), B + 64 + offset + 4 * i as u32), v, "r{i}");
        }
    }
}

#[test]
fn full_queue_host_round_trip() {
    for cpu in [false, true] {
        let mut s = program(&[0xbf00, 0x6008]);
        start(s.bus_mut(), B);
        for i in 8..40 {
            if cpu {
                s.cpu_write32(B + 4 * i, i).unwrap();
            } else {
                w(s.bus_mut(), B + 4 * i, i);
            }
        }
        s.cpu_mut().r[1] = B + 160;
        let state = s.save_state().unwrap();
        let mut restored = program(&[]);
        restored.restore_state(&state).unwrap();
        let mut copy = s.fork().unwrap();
        for sys in [&mut s, &mut restored, &mut copy] {
            assert!(sys.step_one());
            assert_eq!(sys.current_tick(), Tick(1));
            assert!(sys.step_one());
            assert_eq!(sys.current_tick(), Tick(4 * 6400 + 1));
            assert_eq!(sys.bus().next_event(), Some(Tick(5 * 6400)));
        }
        assert!(s.save_state().unwrap() == restored.save_state().unwrap());
        assert!(s.save_state().unwrap() == copy.save_state().unwrap());
    }
}

#[test]
fn host_busy_read_does_not_stall_guest() {
    for cpu in [false, true] {
        let mut s = program(&[0xbf00]);
        start(s.bus_mut(), B);
        if cpu {
            assert_eq!(s.cpu_read32(B), Ok(0x1234));
        } else {
            assert_eq!(r(s.bus_mut(), B), 0x1234);
        }
        let mut copy = s.fork().unwrap();
        assert!(s.step_one());
        copy.run_until(Tick(1));
        assert_eq!(s.current_tick(), Tick(1));
        assert!(s.save_state().unwrap() == copy.save_state().unwrap());
    }
}

#[test]
fn host_backlog_preserves_separate_force_and_erase_slots() {
    let mut s = program(&[0x6008, 0x600a]); // STR r0, [r1]; STR r2, [r1]
    let b = s.bus_mut();
    start(b, B);
    fill(b, B + 32, 8);
    w(b, B + 64, 9);
    // Keep PG set and erase sector zero, away from the buffered word.
    for _ in 0..3 {
        w(b, CR + 256, 0xb6);
    }
    s.cpu_mut().r[..3].copy_from_slice(&[0x72, CR + 256, 0xb6]);
    let mut copy = s.fork().unwrap();
    for sys in [&mut s, &mut copy] {
        assert!(sys.step_one());
        assert_eq!(sys.current_tick(), Tick(6401));
        assert_eq!(sys.peek(B + 64, 4), Some(9));
        assert!(sys.step_one());
        assert_eq!(sys.current_tick(), Tick(2 * 6400 + 2 * 64000000 + 1));
    }
    assert!(s.save_state().unwrap() == copy.save_state().unwrap());
}

#[test]
fn debugger_key_fault_waits_for_step() {
    use mimop::debug::DebugTarget;
    let mut s = program(&[0xe7fe]);
    s.set_mmio_policy(MmioPolicy::Lenient);
    s.halt(0);
    let cpu = s.cpu().clone();
    assert_eq!(s.write_memory(F + 4, &0u32.to_le_bytes()), 4);
    s.run_until(Tick(10));
    assert_eq!(s.cpu(), &cpu);
    s.single_step(0);
    assert_eq!(s.cpu().pc(), 0x0800_0200);
}

// RM0433 §§4.4, 4.5, 4.9. SWAP_BANK follows SWAP_BANK_OPT only on reset.
#[test]
fn bank_swap_preserves_physical_protection() {
    let mut s = program(&[0xe7fe]);
    let b = s.bus_mut();
    b.load_flash(0x100000, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    b.load_flash(0x140000, &[42, 0, 0, 0]);
    options(b);
    w(b, F + 32, 0x8006aad0);
    w(b, F + 44, 0x4010400);
    w(b, OPT, 2);
    s.run_until(Tick(6400001));
    assert_eq!(r(s.bus_mut(), OPT) >> 31, 0);
    s.reset().unwrap();
    let b = s.bus_mut();
    assert_eq!(r(b, OPT) >> 31, 1);
    assert_eq!(r(b, A), 42);
    assert!(b.read32(&(), B).is_err());
    assert_ne!(r(b, SR + 256) & (1 << 23), 0);
    unlock(b, F + 256);
    w(b, CR + 256, 0x2b4);
    assert_ne!(r(b, SR + 256) & WRP, 0);
}

// RM0433 §§4.3.12, 4.9.19–22 and AN5507 Rev 3 §§4–5, Table 1.
#[test]
fn crc_rounds_to_a_burst_and_both_windows_share_the_result() {
    let mut b = bus();
    b.load_flash(0, &std::array::from_fn::<_, 128, _>(|i| i as u8));
    unlock(&mut b, F);
    w(&mut b, CR, 1 << 15);
    w(&mut b, F + 84, 4);
    w(&mut b, F + 88, 120);
    w(&mut b, F + 80, 0x30000);
    b.sync(Tick(32));
    assert_eq!(r(&mut b, SR), 8);
    b.sync(Tick(33));
    assert_eq!(r(&mut b, SR), 1 << 27);
    assert_eq!(r(&mut b, F + 0x15c), 0x8c9f6a57);
    w(&mut b, CR, 0);
    assert_eq!(r(&mut b, F + 92), 0);
}

// RM0433 §4.5, level 2 freezes user options except SWAP_BANK_OPT.
#[test]
fn level_two_keeps_only_bank_swap_writable() {
    let mut b = bus();
    options(&mut b);
    w(&mut b, F + 32, 0x6ccd0);
    w(&mut b, OPT, 2);
    b.sync(Tick(6400000));
    options(&mut b);
    w(&mut b, F + 32, 0x8006aad0);
    w(&mut b, OPT, 2);
    b.sync(Tick(12800000));
    assert_eq!(r(&mut b, F + 28), 0x8006ccd0);
}

// RM0433 §§4.4 and 4.5.4. Removing an active region needs erase authorization.
#[test]
fn pcrop_allows_fetch_and_rejects_unprotected_shrink() {
    let mut s = program(&[0x2007, 0xe7fe]);
    let b = s.bus_mut();
    options(b);
    w(b, F + 44, 0x20001);
    w(b, OPT, 2);
    s.run_until(Tick(6400010));
    assert_eq!(s.cpu().r[0], 7);
    let b = s.bus_mut();
    assert!(b.read32(&(), 0x08000100).is_err());
    w(b, F + 44, 0xfff);
    w(b, OPT, 2 | (1 << 30));
    assert!(b.irq_line(4));
    assert_ne!(r(b, F + 28) & (1 << 30), 0);
    assert_eq!(r(b, F + 40), 0x20001);
    w(b, F + 36, 1 << 30);
    assert!(!b.irq_line(4));
    assert_eq!(r(b, F + 28) & (1 << 30), 0);
}

// RM0433 §§4.3.10, 4.4.3, 4.5.5. Only an authorized erase can remove a secure-only range.
#[test]
fn nonsecure_code_cannot_resize_a_secure_area() {
    let mut b = bus();
    b.load_flash(0x40000, &[0; 4]);
    assert!(b.provision_secure_area(0, 0x0401_0400));
    assert!(b.read32(&(), A).is_err());
    assert_ne!(r(&mut b, SR) & (1 << 24), 0);
    w(&mut b, SR + 4, 1 << 24);
    options(&mut b);
    w(&mut b, F + 52, 0x0402_0400);
    w(&mut b, OPT, 2);
    assert_ne!(r(&mut b, F + 28) & (1 << 30), 0);
    w(&mut b, F + 36, 1 << 30);
    w(&mut b, F + 52, 0x8000_0fff);
    unlock(&mut b, F);
    w(&mut b, CR, 0xb8);
    b.sync(Tick(321_000_000));
    assert_eq!(r(&mut b, A), !0);
    assert_eq!(r(&mut b, F + 48), 0x8000_0fff);
}

// RM0433 §§4.3.9 and 12.3.6. FLASHL sends the detected double error to BRK.
#[test]
fn flash_double_error_break() {
    let mut b = bus();
    b.load_flash(0x40000, &[0xf0; 32]);
    unlock(&mut b, F);
    w(&mut b, CR, 0x32);
    fill(&mut b, A, 0xaaaaaaaa);
    b.sync(Tick(12800));
    w(&mut b, R + 0xf4, 2);
    w(&mut b, R + 0xf0, 1);
    w(&mut b, 0x58000418, 8);
    w(&mut b, 0x40010044, 0x9000);
    assert!(b.read32(&(), A).is_err());
    assert_eq!(r(&mut b, 0x40010044), 0x1000);
    w(&mut b, SR + 4, 1 << 26);
    w(&mut b, 0x40010044, 0x9000);
    assert_eq!(r(&mut b, 0x40010044), 0x9000);
}

#[test]
fn dma_programs_complete_flash_word() {
    // RM0433 §§2.1, 4.3 and 4.4. Both masters feed the same 256-bit programming buffer.
    for mdma in [false, true] {
        let mut b = bus();
        unlock(&mut b, F);
        w(&mut b, CR, 0x32 | EOP);
        let src = 0x24000000;
        for n in 0..8 {
            w(&mut b, src + 4 * n, 0x12340000 + n);
        }
        if mdma {
            w(&mut b, R + 0xd4, 1);
            for (o, v) in [
                (16, 0x507c0aaa),
                (20, 32),
                (24, src),
                (28, A),
                (12, 0x10001),
            ] {
                w(&mut b, 0x52000040 + o, v);
            }
            assert_eq!(r(&mut b, 0x52000040) & 3, 2);
        } else {
            w(&mut b, R + 0xd8, 1);
            for (o, v) in [(4, 8), (8, src), (12, A), (20, 7), (0, 0x5681)] {
                w(&mut b, 0x40020010 + o, v);
            }
            assert_eq!(r(&mut b, 0x40020000) & 40, 32);
        }
        assert_eq!(b.take_unsupported(), None);
        b.sync(Tick(6400));
        assert_ne!(r(&mut b, SR) & EOP, 0);
        for n in 0..8 {
            assert_eq!(r(&mut b, A + 4 * n), 0x12340000 + n);
        }
    }
}
