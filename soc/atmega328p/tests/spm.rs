use mimop::time::Tick;
use mimop_atmega328p::system::Atmega328pSystem as System;

const OUT: u16 = 0xbf07; // OUT SPMCSR, r16
const SPM: u16 = 0x95e8;
const LPM: u16 = 0x95c8;
const BOOT: u32 = 0x3f00;
fn program(code: &[u16], csr: u8, z: u16) -> System {
    let mut s = System::new();
    s.load_flash(
        0x7e00,
        &code
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    s.cpu.pc = BOOT;
    s.cpu.r[16] = csr;
    s.cpu.set_z_reg(z);
    s
}
fn steps(s: &mut System, n: usize) {
    for _ in 0..n {
        assert!(s.step_one().is_some(), "{:?}", s.halt_reason());
    }
}
#[test]
fn special_lpm() {
    for (cmd, z, expected) in [
        (9, 0, 255),
        (9, 1, 255),
        (9, 2, 253),
        (9, 3, 223),
        (33, 0, 30),
        (33, 2, 149),
        (33, 4, 15),
    ] {
        let mut s = program(&[OUT, 0, 0, LPM, 0xb717], cmd, z);
        s.run_until(Tick(7));
        assert_eq!((s.cpu.r[0], s.cpu.r[17]), (expected, 0));
    }
    let mut s = program(&[OUT, 0, 0, 0, LPM], 9, 0);
    s.flash[0] = 42;
    steps(&mut s, 5);
    assert_eq!(s.cpu.r[0], 42);
    let mut s = program(&[OUT, LPM], 33, 3);
    s.run_until(Tick(10));
    assert!(s.halt_reason().unwrap().contains("signature"));
}
#[test]
fn arm_window_and_duplicate_load() {
    for delay in [3, 4] {
        let mut code = vec![OUT];
        code.resize(delay + 1, 0);
        code.extend([SPM, OUT, SPM]);
        let mut s = program(&code, 1, 0);
        steps(&mut s, delay + 3);
        s.step_one();
        assert_eq!(s.is_halted(), delay == 3);
    }
}
#[test]
fn section_locks() {
    for (pc, z, bit) in [(0, 0x7e00, 5), (BOOT, 0, 3)] {
        let mut s = program(&[LPM], 0, z);
        s.load_flash(0, &LPM.to_le_bytes());
        s.cpu.pc = pc;
        s.flash_controller.fuses.lock = !(1 << bit);
        s.step_one();
        assert!(s.halt_reason().unwrap().contains("lock"));
    }
    for (z, bit) in [(0, 2), (0x7e00, 4)] {
        let mut s = program(&[OUT, SPM], 3, z);
        s.flash_controller.fuses.lock = !(1 << bit);
        s.run_until(Tick(5));
        assert!(s.halt_reason().unwrap().contains("lock"));
    }
}
#[test]
fn eeprom_blocks_special_read() {
    let mut s = program(&[OUT, LPM], 9, 0);
    s.flash[0] = 42;
    s.eeprom.io_write(0x3f, 4);
    s.eeprom.io_write(0x3f, 2);
    assert!(s.eeprom.is_busy());
    steps(&mut s, 2);
    assert_eq!(s.cpu.r[0], 42);
}

#[test]
fn programming_boundaries() {
    for z in [0, 0x7000] {
        let setup = || {
            let mut s = program(&[OUT, SPM, OUT, SPM, 0, 0xcfff], 1, z);
            s.cpu.r[0] = 0x25;
            steps(&mut s, 2);
            s.cpu.r[16] = 3;
            s.flash[z as usize] = 0;
            steps(&mut s, 2);
            s
        };
        let mut a = setup();
        let mut b = setup();
        let end = 72006;
        for tick in [end - 1, end] {
            while a.current_tick.0 < tick {
                a.step_one().unwrap();
            }
            b.run_until(Tick(tick));
            assert_eq!(a.current_tick, b.current_tick);
            assert_eq!(a.cpu.pc, b.cpu.pc);
            assert_eq!(a.flash, b.flash);
            assert_eq!(b.flash[z as usize], if tick < end { 0 } else { 255 });
            assert_eq!(
                b.flash_controller.csr(),
                if z == 0 { 64 } else { 0 } | if tick < end { 3 } else { 0 }
            );
        }
        b.cpu.pc = BOOT;
        b.cpu.r[16] = 5;
        steps(&mut b, 2);
        b.cpu.pc = BOOT + 4;
        b.run_until(Tick(b.current_tick.0 + 71996));
        assert_eq!(&b.flash[z as usize..][..3], &[0x25, 0, 255]);
    }
}
#[test]
fn blocked_rww_and_reenable() {
    for op in [0, 1, 17, LPM] {
        let mut s = program(&[OUT, SPM, 0xcfff, OUT, SPM, LPM], 3, 0);
        s.run_until(Tick(72001));
        match op {
            0 => s.cpu.pc = 0,
            LPM => s.cpu.pc = BOOT + 5,
            _ => {
                s.cpu.pc = BOOT + 3;
                s.cpu.r[16] = op as u8;
                steps(&mut s, 2);
            }
        }
        s.step_one();
        if matches!(op, 0 | LPM) {
            assert!(s.halt_reason().unwrap().contains("RWWSB"))
        } else {
            assert_eq!(s.cpu.r[0], 255);
            assert_eq!(s.flash_controller.csr(), 0)
        }
    }
}
#[test]
fn lock_programming_and_level_irq() {
    let mut s = program(&[OUT, SPM, 0, 0xcfff], 0x89, 0);
    s.cpu.r[0] = 0xfc;
    s.cpu.sreg = 128;
    s.load_flash(100, &0x9518u16.to_le_bytes());
    s.run_until(Tick(72000));
    assert_eq!(s.flash_controller.fuses.lock, 255);
    steps(&mut s, 1);
    assert_eq!(s.flash_controller.fuses.lock, 252);
    assert_eq!(s.cpu.pc, 50);
    steps(&mut s, 2);
    assert_eq!(s.cpu.pc, 50);
}

#[test]
fn refetch_programmed_word_and_preserve_zero_bits() {
    let mut s = program(&[OUT, SPM, OUT, SPM, 0xcfff, OUT, SPM], 1, 0);
    s.load_flash(0, &0xe00fu16.to_le_bytes());
    s.cpu.pc = 0;
    steps(&mut s, 1);
    assert_eq!(s.cpu.r[16], 15);
    s.cpu.pc = BOOT;
    s.cpu.r[0] = 0x35;
    s.cpu.r[1] = 0xff;
    s.cpu.r[16] = 1;
    steps(&mut s, 2);
    s.cpu.r[16] = 5;
    s.run_until(Tick(72007));
    s.cpu.r[16] = 17;
    s.cpu.pc = BOOT + 5;
    steps(&mut s, 2);
    s.cpu.pc = 0;
    steps(&mut s, 1);
    assert_eq!(s.cpu.r[16], 5);
}

#[test]
fn boot_reset_and_vectors() {
    for high in [0xd8, 0xda, 0xdc, 0xde, 0xdf] {
        let mut s = System::new();
        s.flash_controller.fuses.high = high;
        let boot = s.flash_controller.boot_start();
        let reset = if high & 1 == 0 { boot } else { 0 };
        s.external_reset();
        assert_eq!(s.cpu.pc, reset);
        s.wdt_system_reset();
        assert_eq!(s.cpu.pc, reset);
    }
    for delay in [0, 3, 4] {
        let mut code = vec![0xbf05];
        code.resize(delay + 1, 0);
        code.extend([0xbf15, 0, OUT, 0]);
        let mut s = program(&code, 1, 0);
        s.cpu.r[17] = 2;
        steps(&mut s, delay + 2);
        s.cpu.r[16] = 128;
        s.cpu.sreg = 128;
        steps(&mut s, 2);
        assert_eq!(s.cpu.pc, if delay < 4 { BOOT + 50 } else { 50 });
    }
}
#[test]
fn ivce_masks_pending_irq() {
    let mut s = program(&[OUT, 0xbf15, 0xbf25, 0], 128, 0);
    s.cpu.r[17] = 1;
    s.cpu.r[18] = 2;
    steps(&mut s, 1);
    s.cpu.sreg = 128;
    steps(&mut s, 2);
    assert_eq!(s.cpu.pc, BOOT + 3);
    steps(&mut s, 1);
    assert_eq!(s.cpu.pc, BOOT + 50);
}

#[test]
fn resume_page_write() {
    use mimop::state::SaveState;
    for z in [0, 0x7000] {
        let mut s = program(&[OUT, SPM, OUT, SPM, 0xcfff], 1, z);
        s.flash[z as usize] = 255;
        s.cpu.r[0] = 0x41;
        s.flash_controller.fuses.low = 0x62;
        steps(&mut s, 2);
        s.cpu.r[16] = 5;
        let mut restored = System::new();
        restored.restore_state(&s.save_state().unwrap()).unwrap();
        restored.run_until(Tick(250));
        s.run_until(Tick(250));
        restored
            .restore_state(&restored.save_state().unwrap())
            .unwrap();
        for tick in [72004, 72006] {
            while s.current_tick.0 < tick {
                s.step_one().unwrap();
            }
            restored.run_until(Tick(tick));
            assert_eq!(
                restored.flash[z as usize],
                if tick < 72006 { 255 } else { 0x41 }
            );
            assert_eq!(s.save_state().unwrap(), restored.save_state().unwrap());
        }
    }
}

#[test]
fn partial_image_leaves_erased_flash() {
    let mut s = System::new();
    s.load_flash(1, &[0]);
    assert_eq!(&s.flash[..3], &[255, 0, 255]);
    assert_eq!(s.flash[32767], 255);
}

#[test]
fn signature_expires_before_fourth_cycle_and_spm_does_nothing() {
    let mut s = program(&[OUT, 0, 0, 0, OUT, SPM], 33, 0);
    steps(&mut s, 4);
    assert_eq!(s.flash_controller.csr(), 0);
    steps(&mut s, 2);
    assert_eq!(s.flash_controller.csr(), 0);
    s.cpu.pc = BOOT + 4;
    s.cpu.r[16] = 1;
    steps(&mut s, 2);
}

#[test]
fn buffer_is_discarded_by_rwwsre_and_eeprom_programming() {
    let mut s = program(&[OUT, SPM, OUT, OUT, SPM, 0xbb1f, 0xbb2f, OUT, SPM], 1, 0);
    steps(&mut s, 2);
    s.cpu.r[16] = 17;
    steps(&mut s, 1);
    s.cpu.r[16] = 1;
    steps(&mut s, 2);
    s.cpu.r[17] = 4;
    s.cpu.r[18] = 2;
    steps(&mut s, 2);
    assert!(s.eeprom.is_busy());
    while s.eeprom.is_busy() {
        s.eeprom.tick();
    }
    steps(&mut s, 2);

    let mut s = program(&[OUT, SPM, 0xbb1f, 0xbb2f], 3, 0);
    s.cpu.r[17] = 4;
    s.cpu.r[18] = 2;
    steps(&mut s, 4);
    assert!(!s.eeprom.is_busy());
}

#[test]
fn reset_keeps_active_write_but_drops_uncommitted_words() {
    let mut s = program(&[OUT, SPM, OUT, SPM, 0xcfff], 1, 0x7000);
    s.flash_controller.fuses.high = 0xde;
    steps(&mut s, 2);
    s.external_reset();
    s.run_until(Tick(s.current_tick.0 + u64::from(s.reset_remaining())));
    s.cpu.r[0] = 0x58;
    steps(&mut s, 2);
    s.cpu.r[16] = 5;
    steps(&mut s, 2);
    s.external_reset();
    let end = s.current_tick.0 + 71996;
    s.run_until(Tick(end));
    assert_eq!(s.cpu.pc, BOOT);
    assert_eq!(s.flash[0x7000], 0x58);
}
