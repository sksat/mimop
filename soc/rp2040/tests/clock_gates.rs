//! RP2040 §§2.11, 2.13 and 2.15: blocks without a clock and blocks held in reset.
use mimop::{debug::DebugTarget, state::SaveState, time::Tick};
use mimop_rp2040::{bus::WriteKind, system::Rp2040System as System};

const CODE: u32 = 0x2004_1000;
const FAULT: u32 = 0x2004_1040;
const WAKE: u32 = 0xa0;
const SLEEP: u32 = 0xa8;

/// Code, vectors and stack sit in SRAM5, so the other banks can lose their clock.
fn running(code: &[u16]) -> System {
    let mut s = System::new();
    let mut load = |address: u32, half: &[u16]| {
        let bytes: Vec<u8> = half.iter().flat_map(|h| h.to_le_bytes()).collect();
        s.bus.sram_mut().load(address, &bytes);
    };
    load(CODE, code);
    load(FAULT, &[0xe7fe]);
    let fault = FAULT | 1;
    load(0x2004_1100 + 12, &[fault as u16, (fault >> 16) as u16]);
    s.set_boot_params(CODE, 0x2004_2000, 0x2004_1100);
    s.core0.cpu.pc = CODE;
    s.core0.cpu.sp_main = 0x2004_2000;
    s.write_ppb(0, 0xe000_ed08, 0x2004_1100);
    s
}

fn gate(s: &mut System, offset: u32, bit: u32) {
    let address = 0x4000_8000 + offset + bit / 32 * 4;
    assert_eq!(
        s.write_memory(address, &(1u32 << (bit % 32)).to_le_bytes()),
        4
    );
}

fn stop_clock(s: &mut System, bank: u32, bit: u32) {
    // The atomic alias clears one enable.
    gate(s, 0x3000 + bank, bit);
}

/// `ldr r0, [r1]` and `str r0, [r1]`, then a loop.
fn reaches(address: u32, prepare: impl Fn(&mut System)) -> [bool; 2] {
    [0x6808, 0x6008].map(|op| {
        let mut s = running(&[op, 0xe7fe]);
        s.core0.cpu.r[1] = address;
        prepare(&mut s);
        s.run_until(Tick(40));
        assert!(!s.is_halted(), "{address:#x} {:?}", s.halt_reason());
        s.core0.cpu.pc == CODE + 2
    })
}

#[test]
fn a_stopped_bus_clock_makes_registers_unreachable() {
    for (bit, address) in [
        (2, 0x4004_c004),
        (3, 0x4003_0000),
        (5, 0x5000_0400),
        (6, 0x4004_4000),
        (7, 0x4004_8000),
        (8, 0x4001_4004),
        (8, 0x4001_800c),
        (10, 0x4006_4000),
        (11, 0x4001_c004),
        (11, 0x4002_0004),
        (12, 0x5020_00c8),
        (13, 0x5030_00c8),
        (14, 0x4002_8008),
        (15, 0x4002_c008),
        (16, 0x4001_0008),
        (17, 0x4005_0000),
        (18, 0x4000_c004),
        (20, 0x4006_0000),
        (22, 0x4005_c004),
        (23, 0xd000_0020),
        (25, 0x4003_c000),
        (27, 0x4004_0000),
        (28, 0x2000_0000),
        (29, 0x2000_0004),
        (32, 0x2004_0000),
        (34, 0x4000_4008),
        (37, 0x4005_4010),
        (39, 0x4003_4024),
        (41, 0x4003_8024),
        (42, 0x5010_0000),
        (42, 0x5011_0040),
        (44, 0x4005_800c),
        (45, 0x1400_0000),
        (46, 0x4002_4000),
    ] {
        assert_eq!(reaches(address, |_| {}), [true; 2], "{address:#x}");
        let gated = |s: &mut System| stop_clock(s, WAKE, bit);
        assert_eq!(reaches(address, gated), [false; 2], "{address:#x} {bit}");
    }
}

#[test]
fn a_stopped_function_clock_leaves_registers_reachable() {
    for (bit, address) in [
        (1, 0x4004_c004),
        (21, 0x4005_c004),
        (24, 0x4003_c000),
        (26, 0x4004_0000),
        (38, 0x4003_4024),
        (40, 0x4003_8024),
        (43, 0x5011_0040),
        // JTAG reaches only the boundary scan of an external probe.
        (9, 0x4000_8040),
    ] {
        let gated = |s: &mut System| stop_clock(s, WAKE, bit);
        assert_eq!(reaches(address, gated), [true; 2], "{address:#x} {bit}");
    }
}

// §2.15.3.5.1: without them the processors could not turn any clock on again.
#[test]
fn wake_mode_keeps_the_bus_fabric_and_the_clock_registers() {
    for bit in [0, 4] {
        let gated = |s: &mut System| stop_clock(s, WAKE, bit);
        assert_eq!(reaches(0x4000_8040, gated), [true; 2], "{bit}");
        let mut s = running(&[0xe7fe]);
        gated(&mut s);
        assert_eq!(s.periph.clocks.read(0xa0), !(1 << bit));
        assert_eq!(s.periph.clocks.read(0xb0), u32::MAX);
    }
}

// §2.5: a channel that reads a block without a clock reports a bus error.
#[test]
fn dma_reports_a_bus_error_for_a_stopped_pio() {
    for off in [false, true] {
        let mut s = running(&[0xe7fe]);
        if off {
            stop_clock(&mut s, WAKE, 12);
        }
        s.dma.write_reg(0, 0x5020_0010, WriteKind::Normal);
        s.dma.write_reg(4, 0x2000_0000, WriteKind::Normal);
        s.dma.write_reg(8, 1, WriteKind::Normal);
        s.dma.write_reg(12, 0x003f_8009, WriteKind::Normal);
        s.run_until(Tick(40));
        assert_eq!(
            (s.dma.read_reg(12) >> 30, s.halt_reason()),
            (u32::from(off) * 3, None)
        );
    }
}

// §2.11.2 lets the watchdog lose its clock while the processors sleep.
#[test]
fn watchdog_waits_while_its_clock_is_stopped() {
    for (bit, resets) in [(44, false), (9, true)] {
        let mut s = running(&[0xbf30, 0xe7fd]);
        s.write_ppb(0, 0xe000_ed10, 4);
        stop_clock(&mut s, SLEEP, bit);
        s.periph.psm.write(8, 0x1_fffc, WriteKind::Normal);
        s.periph
            .watchdog
            .write(0x2c, 6 | 1 << 9, WriteKind::Normal, 0);
        s.periph.watchdog.write(4, 2_000, WriteKind::Normal, 0);
        s.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
        s.refresh_system_deadline();
        s.run_until(Tick(100_000));
        assert!(s.in_deep_sleep());
        let mut slow = s.fork().unwrap();
        s.run_until(Tick(100_300));
        for _ in 0..300 {
            slow.step_one();
        }
        assert!(s.save_state().unwrap() == slow.save_state().unwrap());
        s.run_until(Tick(1_000_000));
        let now = s.current_tick.0;
        assert_eq!(s.periph.watchdog.read(8, now) != 0, resets);
        if !resets {
            // RP2040-E1 takes two per microsecond.
            let left = s.periph.watchdog.read(0, now) & 0xff_ffff;
            assert!((1_990..=2_000).contains(&left), "{left}");
            // Six periods of the ring oscillator make a tick, so the rest takes 923 us.
            gate(&mut s, 0x2000 + SLEEP, bit);
            s.run_until(Tick(1_000_000 + 114_000));
            assert_eq!(s.periph.watchdog.read(8, s.current_tick.0), 0);
            s.run_until(Tick(1_000_000 + 116_000));
            assert_ne!(s.periph.watchdog.read(8, s.current_tick.0), 0);
        }
    }
}

const PSM: u32 = 0x4001_0000;
/// Writes `r0` to `[r1]`, loads `r2` from `[r3]`, then `r4` to `[r1]`, and loads `r5`.
const FORCE: [u16; 5] = [0x6008, 0x681a, 0x600c, 0x681d, 0xe7fe];

#[test]
fn a_block_held_in_reset_is_unreachable_until_released() {
    for (stage, address) in [
        (0, 0x4006_0000),
        (1, 0x4002_4000),
        (2, 0x4000_8040),
        (3, 0x4000_c004),
        (5, 0),
        (6, 0x2000_0000),
        (10, 0x2004_0000),
        (12, 0x1400_0000),
        (13, 0x4006_4000),
        (14, 0xd000_0020),
    ] {
        for skip_read in [false, true] {
            let mut code = FORCE;
            if skip_read {
                code[1] = 0xbf00;
            }
            let mut s = running(&code);
            // Every other stage stays on.
            s.periph
                .psm
                .write(0, 0x1_ffff & !(1 << stage), WriteKind::Normal);
            s.core0.cpu.r[0] = 1 << stage;
            s.core0.cpu.r[1] = PSM + 4;
            s.core0.cpu.r[3] = address;
            s.run_until(Tick(40));
            let end = if skip_read { CODE + 8 } else { FAULT };
            assert_eq!(s.core0.cpu.pc, end, "stage {stage} {:?}", s.halt_reason());
        }
    }
}

#[test]
fn entering_reset_restores_registers_but_not_memory() {
    let mut s = running(&FORCE);
    s.periph
        .psm
        .write(0, 0x1_ffff & !(1 << 3), WriteKind::Normal);
    s.periph.pwm.write(4, 0x20);
    s.bus.sram_mut().load(0x2004_0000, &[7]);
    s.core0.cpu.r[0] = 1 << 3;
    s.core0.cpu.r[1] = PSM + 4;
    s.core0.cpu.r[3] = 0x2004_0000;
    s.run_until(Tick(40));
    assert_eq!(s.core0.cpu.pc, CODE + 8);
    // §2.14: the reset controller comes back with every peripheral in reset.
    assert_eq!(s.periph.pwm.read(4), 0x10);
    assert_eq!(s.core0.cpu.r[5], 7);
}

// §2.13.1: a stage without reset done keeps every later stage in reset.
#[test]
fn a_forced_off_stage_takes_the_processors_down() {
    let mut s = running(&FORCE);
    s.core0.cpu.r[0] = 1 << 5;
    s.core0.cpu.r[1] = PSM + 4;
    s.run_until(Tick(10_000));
    assert_eq!(s.periph.psm.read(12), 0x1f);
    assert!(!s.core0.is_running() && !s.core1.is_running());
    assert!(!s.is_halted());
    s.run_pin_reset();
    s.run_until(Tick(10_040));
    assert_eq!(s.periph.psm.read(12), 0x1_ffff);
    assert!(s.core0.is_running());
}
