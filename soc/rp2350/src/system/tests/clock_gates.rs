//! RP2350 §§2.1.4, 6.5, 7.4 and 8.1.3.5: clock gates, the PSM and the APB bridge.

use super::super::*;
use Rp2350System as System;
use mimop::state::SaveState;

const CODE: u32 = 0x2008_0000;
const CODE1: u32 = CODE + 0x200;
const FAULT: u32 = CODE + 0x100;
const VTOR: u32 = CODE + 0x800;
const CLOCKS: u32 = 0x4001_0000;
const WAKE: u32 = 0xac;
const SLEEP: u32 = 0xb4;
const PSM: u32 = 0x4001_8000;
const DMA: u32 = 0x5000_0000;
const TIMEOUT: u64 = 65_535;

fn load(s: &mut System, address: u32, code: &[u16]) {
    let bytes: Vec<_> = code.iter().flat_map(|op| op.to_le_bytes()).collect();
    s.bus.sram_mut().load(address, &bytes);
}

/// Core 0 runs `code` from SRAM8. Its HardFault handler loops at `FAULT`.
fn running(code: &[u16]) -> System {
    let mut s = System::new();
    load(&mut s, CODE, code);
    load(&mut s, CODE1, &[0xbf20, 0xe7fd]);
    load(&mut s, FAULT, &[0xe7fe]);
    for exception in 2..7 {
        let vector = (FAULT | 1).to_le_bytes();
        s.bus.sram_mut().load(VTOR + 4 * exception, &vector);
    }
    s.scs0.write(0xd08, VTOR);
    let cpu = arm(&mut s, 0);
    cpu.reg.set_pc(CODE);
    cpu.reg.set_sp_main(CODE + 0x800);
    s
}

fn arm(s: &mut System, core: usize) -> &mut CpuState {
    match if core == 0 {
        &mut s.core0
    } else {
        &mut s.core1
    } {
        CpuCore::Arm(cpu) => cpu,
        CpuCore::RiscV(_) => unreachable!(),
    }
}

fn poke(s: &mut System, address: u32, value: u32) {
    assert_eq!(s.probe_write(address, &value.to_le_bytes()), 4);
}

fn stop_clock(s: &mut System, bank: u32, bit: u32) {
    // The atomic alias clears one enable.
    poke(s, CLOCKS + 0x3000 + bank + bit / 32 * 4, 1 << (bit % 32));
}

/// The SDK runs clk_adc from pll_usb and clk_hstx from clk_sys.
fn start_clocks(s: &mut System) {
    let stable = s.current_tick().0 + 10_000;
    poke(s, 0x4002_3000, 3 << 14);
    poke(s, 0x4004_8000, 0x00fa_baa0);
    s.run_until(Tick(stable));
    for (base, fbdiv, div) in [(0x4005_0000, 125, 0x5_2000), (0x4005_8000, 100, 0x5_5000)] {
        poke(s, base + 8, fbdiv);
        poke(s, base + 4, 0);
        poke(s, base + 12, div);
    }
    poke(s, CLOCKS + 0x6c, 1 << 11);
    poke(s, CLOCKS + 0x54, 1 << 11);
}

/// `ldr r0, [r1]` and `str r0, [r1]`, then a loop.
fn reaches(address: u32, prepare: impl Fn(&mut System)) -> [bool; 2] {
    [0x6808, 0x6008].map(|op| {
        let mut s = running(&[0xe7fe]);
        start_clocks(&mut s);
        load(&mut s, CODE, &[op, 0xe7fe]);
        let cpu = arm(&mut s, 0);
        cpu.reg.set_pc(CODE);
        cpu.reg.r[0] = 0;
        cpu.reg.r[1] = address;
        prepare(&mut s);
        let end = Tick(s.current_tick().0 + 40);
        s.run_until(end);
        assert!(!s.is_halted(), "{address:#x} {:?}", s.halt_reason());
        arm(&mut s, 0).reg.pc() == CODE + 2
    })
}

#[test]
fn a_stopped_bus_clock_makes_registers_unreachable() {
    for (bit, address) in [
        (1, 0x4006_0060),
        (3, 0x400a_0004),
        (5, 0x4006_8000),
        (7, 0x5000_0400),
        (8, 0x4015_8004),
        (10, 0x400c_0000),
        (10, 0x5060_0000),
        (11, 0x4009_0000),
        (12, 0x4009_8000),
        (13, 0x4002_8004),
        (13, 0x4003_0004),
        (16, 0x4012_0100),
        (17, 0x4003_8008),
        (17, 0x4004_0008),
        (18, 0x5020_00c8),
        (19, 0x5030_00c8),
        (20, 0x5040_00c8),
        (21, 0x4005_0008),
        (22, 0x4005_8008),
        (24, 0x4010_0050),
        (25, 0x400a_8000),
        (26, 0x4002_0004),
        (28, 0x400e_800c),
        (29, 0x4001_8008),
        (30, 0x400f_8000),
        (31, 0xd000_0020),
        (33, 0x4008_0000),
        (35, 0x4008_8000),
        (36, 0x2000_0000),
        (37, 0x2000_0004),
        (45, 0x2008_1000),
        (46, 0x4000_8008),
        (47, 0x4000_0000),
        (48, 0x4016_0000),
        (50, 0x4010_8000),
        (51, 0x400b_0010),
        (52, 0x400b_8010),
        (53, 0x400f_0100),
        (55, 0x4007_0024),
        (57, 0x4007_8024),
        (58, 0x5010_0000),
        (58, 0x5011_0040),
        (60, 0x400d_800c),
        (61, 0x400d_0000),
        (62, 0x4004_8000),
    ] {
        assert_eq!(reaches(address, |_| {}), [true; 2], "{address:#x}");
        let gated = |s: &mut System| stop_clock(s, WAKE, bit);
        assert_eq!(reaches(address, gated), [false; 2], "{address:#x} {bit}");
    }
}

#[test]
fn a_stopped_function_clock_leaves_registers_reachable() {
    for (bit, address) in [
        (32, 0x4008_0000),
        (34, 0x4008_8000),
        (49, 0x4010_8000),
        (54, 0x4007_0024),
        (56, 0x4007_8024),
        (59, 0x5011_0040),
        // JTAG reaches only the boundary scan of an external probe.
        (14, CLOCKS + 0x40),
    ] {
        let gated = |s: &mut System| stop_clock(s, WAKE, bit);
        assert_eq!(reaches(address, gated), [true; 2], "{address:#x} {bit}");
    }
}

// §8.1.3.5.1: without them the processors could not turn any clock on again.
#[test]
fn wake_mode_keeps_the_bus_fabric_and_the_clock_registers() {
    for bit in [0, 6] {
        let gated = |s: &mut System| stop_clock(s, WAKE, bit);
        assert_eq!(reaches(CLOCKS + 0x40, gated), [true; 2], "{bit}");
    }
}

#[test]
fn clock_gates_are_not_reported_as_approximate() {
    let mut s = running(&[0xe7fe]);
    for bit in 0..63 {
        stop_clock(&mut s, WAKE, bit);
    }
    assert!(!s.leniencies().contains(&Leniency::PowmanTiming));
}

/// Registers behind an asynchronous crossing, with the gate that stops its far side.
const CROSSINGS: [(u32, u32); 4] = [
    (2, 0x400a_0004),
    (9, 0x400c_0000),
    (15, 0x4012_0100),
    (23, 0x4010_0050),
];

#[test]
fn the_apb_bridge_abandons_a_transfer_that_the_slave_never_answers() {
    for (bit, address) in CROSSINGS {
        for stepped in [false, true] {
            for op in [0x6808, 0x6008] {
                let mut s = running(&[0xe7fe]);
                start_clocks(&mut s);
                stop_clock(&mut s, WAKE, bit);
                load(&mut s, CODE, &[op, 0xe7fe]);
                // A handler that leaves a trace: `movs r7, #1; b .`
                load(&mut s, FAULT, &[0x2701, 0xe7fe]);
                let start = s.current_tick().0;
                let cpu = arm(&mut s, 0);
                cpu.reg.set_pc(CODE);
                cpu.reg.r[1] = address;
                let until = |s: &mut System, tick| {
                    while stepped && s.current_tick().0 < tick {
                        s.step_one();
                    }
                    s.run_until(Tick(tick));
                };
                until(&mut s, start + TIMEOUT);
                assert_eq!(arm(&mut s, 0).reg.r[7], 0, "{address:#x}");
                until(&mut s, start + TIMEOUT + 4);
                assert_eq!(arm(&mut s, 0).reg.r[7], 1, "{address:#x}");
                // §3.7.5 CFSR: PRECISERR and BFARVALID.
                assert_eq!(s.scs0.read(0xd28) >> 8 & 0xff, 0x82);
                assert_eq!(s.scs0.read(0xd38), address);
            }
        }
    }
}

// Table 612 and §8.1.4: clk_adc and clk_hstx are disabled at reset.
#[test]
fn a_stopped_generator_stalls_the_same_registers() {
    for (ctrl, address) in [(0x6c, 0x400a_0004), (0x54, 0x400c_0000)] {
        let off = |s: &mut System| poke(s, CLOCKS + ctrl, 0);
        assert_eq!(reaches(address, off), [false; 2], "{address:#x}");
    }
    let no_pll = |s: &mut System| poke(s, 0x4005_8004, 0x2d);
    assert_eq!(reaches(0x400a_0004, no_pll), [false; 2]);
}

#[test]
fn a_stalled_transfer_holds_the_other_core_off_the_apb_but_not_the_ahb() {
    // Core 1 loops on `ldr r0, [r1]; adds r7, #1`.
    for (address, held) in [(0x400b_0028, true), (DMA + 0x400, false)] {
        let mut s = running(&[0xe7fe]);
        start_clocks(&mut s);
        load(&mut s, CODE, &[0x6808, 0xe7fe]);
        load(&mut s, CODE1, &[0x6808, 0x3701, 0xe7fc]);
        s.launch_core1(CODE1 | 1, CODE + 0x700, VTOR);
        arm(&mut s, 1).reg.r[1] = address;
        stop_clock(&mut s, WAKE, 2);
        let start = s.current_tick().0;
        let cpu = arm(&mut s, 0);
        cpu.reg.set_pc(CODE);
        cpu.reg.r[1] = 0x400a_0004;
        s.run_until(Tick(start + TIMEOUT - 10));
        let laps = arm(&mut s, 1).reg.r[7];
        assert_eq!(laps <= 1, held, "{address:#x} {laps}");
        s.run_until(Tick(start + TIMEOUT + 100));
        assert!(arm(&mut s, 1).reg.r[7] > laps + 10);
    }
}

// §12.6.7: "accessed ADC whilst clk_adc was stopped".
#[test]
fn dma_reports_the_timeout_as_a_bus_error() {
    for (read, write, flag) in [
        (0x400a_0004, 0x2000_0000, 1 << 30),
        (0x2000_0000, 0x400c_0000, 1 << 29),
    ] {
        let mut s = running(&[0xe7fe]);
        poke(&mut s, 0x4002_3000, 1 << 2 | 1 | 1 << 3);
        let start = s.current_tick().0;
        poke(&mut s, DMA, read);
        poke(&mut s, DMA + 4, write);
        poke(&mut s, DMA + 8, 1);
        // EN, word, unpaced.
        poke(&mut s, DMA + 0xc, 1 | 2 << 2 | 0x3f << 17);
        s.run_until(Tick(start + TIMEOUT - 2));
        assert_eq!(s.dma.read_reg(0xc) >> 29, 0);
        s.run_until(Tick(start + TIMEOUT + 4));
        assert_eq!(s.dma.read_reg(0xc) & 0xe000_0000, flag | 1 << 31);
    }
}

// The channel that the bridge stalled takes the error, whoever is ready by then.
#[test]
fn a_stalled_dma_transfer_outlives_its_request() {
    let mut s = running(&[0xe7fe]);
    poke(&mut s, 0x4002_3000, 1 << 2 | 1 | 1 << 3);
    s.periph.uart0.write(0x30, 0x301);
    s.periph.uart0.write(0x48, 1);
    s.periph.uart0.inject_rx(b'a');
    let start = s.current_tick().0;
    // UART0 RX to HSTX_CTRL on channel 0, memory to memory on channel 1.
    for (ch, read, write, treq) in [
        (0, 0x2000_0000, 0x400c_0000, 29),
        (1, 0x2000_0000, 0x2000_0010, 0x3f),
    ] {
        let base = DMA + ch * 0x40;
        poke(&mut s, base, read);
        poke(&mut s, base + 4, write);
        poke(&mut s, base + 8, 1);
        if ch == 1 {
            s.run_until(Tick(start + 10));
            s.periph.uart0.read(0);
        }
        poke(&mut s, base + 0xc, 1 | 2 << 2 | treq << 17);
    }
    let mut slow = s.fork().unwrap();
    s.run_until(Tick(start + TIMEOUT + 20));
    while slow.current_tick.0 < start + TIMEOUT + 20 {
        slow.step_one();
    }
    assert!(s.save_state().unwrap() == slow.save_state().unwrap());
    assert_eq!(s.dma.read_reg(0xc) & 0xe000_0000, 1 << 31 | 1 << 29);
    assert_eq!(s.dma.read_reg(0x4c) & 0xe400_0000, 0);
}

/// Writes `r0` to `[r1]`, then counts in `r7`.
const FORCE: [u16; 3] = [0x6008, 0x3701, 0xe7fd];

// §7.4: every stage after the selected one goes into reset, the processors included.
#[test]
fn a_forced_off_stage_resets_the_rest_of_the_chain() {
    for stage in 1..23 {
        let mut s = running(&FORCE);
        s.bus.sram_mut().load(0x2000_0000, &[7]);
        s.periph.pwm.write(4, 0x20);
        poke(&mut s, 0xd000_0038, 1 << 3);
        let cpu = arm(&mut s, 0);
        cpu.reg.r[0] = 1 << stage;
        cpu.reg.r[1] = PSM + 4;
        s.run_until(Tick(100));
        assert!(!s.is_halted(), "{stage} {:?}", s.halt_reason());
        assert_eq!(s.periph.sysctrl.psm.read(12), (1 << stage) - 1);
        // SIO drops its outputs at once, not when it leaves reset.
        assert_eq!(s.periph.sio.gpio.oe() == 0, stage <= 21, "{stage}");
        assert_eq!(s.periph.pwm.read(4) == 0x10, stage <= 4, "{stage}");
        assert_eq!(s.bus.sram().read8(0x2000_0000), Some(7));
        let pc = arm(&mut s, 0).reg.pc();
        s.run_until(Tick(200));
        assert_eq!(arm(&mut s, 0).reg.pc(), pc);
        assert!(!s.leniencies().contains(&Leniency::PowmanTiming));
    }
}

// A debugger releases the stage. DMA and the debugger cannot use it before that.
#[test]
fn a_held_stage_is_unreachable_for_dma() {
    for (stage, read) in [(9, 0x400e_0000), (11, 0x2000_0004), (22, 0x4006_0060)] {
        for held in [false, true] {
            let mut s = running(&[0xe7fe]);
            poke(&mut s, 0x4002_3000, 1 << 2);
            if held {
                poke(&mut s, PSM + 4, 1 << stage);
            }
            poke(&mut s, DMA, read);
            poke(&mut s, DMA + 4, 0x2000_0000);
            poke(&mut s, DMA + 8, 1);
            poke(&mut s, DMA + 0xc, 1 | 2 << 2 | 0x3f << 17);
            s.run_until(Tick(40));
            assert_eq!(s.dma.read_reg(0xc) >> 30 & 1 != 0, held, "{stage}");
        }
    }
}

// §6.5.2 lets the watchdog lose its clock while the processors sleep.
#[test]
fn watchdog_waits_while_its_clock_is_stopped() {
    for (bit, resets) in [(28 + 32, false), (14, true)] {
        // `wfi` in a loop, with SCR.SLEEPDEEP.
        let mut s = running(&[0xbf30, 0xe7fd]);
        s.scs0.write(0xd10, 4);
        stop_clock(&mut s, SLEEP, bit);
        poke(&mut s, PSM + 8, 0x01ff_fff0);
        // TICKS.WATCHDOG: 12 cycles of clk_ref, running.
        poke(&mut s, 0x4010_8000 + 0x34, 12);
        poke(&mut s, 0x4010_8000 + 0x30, 1);
        poke(&mut s, 0x400d_8004, 2_000);
        poke(&mut s, 0x400d_a000, 1 << 30);
        s.run_until(Tick(100_000));
        let mut slow = s.fork().unwrap();
        s.run_until(Tick(100_300));
        while slow.current_tick.0 < 100_300 {
            slow.step_one();
        }
        assert!(s.save_state().unwrap() == slow.save_state().unwrap());
        s.run_until(Tick(2_000_000));
        let now = s.current_tick.0;
        let watchdog = &s.periph.sysctrl.watchdog;
        assert_eq!(watchdog.read(8, now) != 0, resets);
        if !resets {
            let left = watchdog.read(0, now) & 0xff_ffff;
            assert!((1_990..=2_000).contains(&left), "{left}");
        }
    }
}

/// §12.8: with SOURCE = clk_sys the timer does not need the tick generator, and it returns to
/// the phase that the generator has kept.
#[test]
fn a_timer_on_clk_sys_runs_without_the_reference_ticks() {
    let mut s = running(&[0xe7fe]);
    start_clocks(&mut s);
    poke(&mut s, 0x400b_0038, 1);
    let (_, bit) = (0..64)
        .map(|bit| (gate::REF_TICKS >> bit, bit))
        .find(|(mask, _)| *mask == 1)
        .unwrap();
    stop_clock(&mut s, WAKE, bit);
    let now = s.current_tick();
    let raw = |s: &System| {
        let t = s.current_tick();
        [&s.periph.timer0, &s.periph.timer1].map(|timer| timer.debug_read(t, 0x28))
    };
    let before = raw(&s);
    let mut slow = s.fork().unwrap();
    s.run_until(Tick(now.0 + 1_000));
    while slow.current_tick() < s.current_tick() {
        slow.step_one();
    }
    assert!(s.save_state().unwrap() == slow.save_state().unwrap());
    let after = raw(&s);
    assert_eq!([after[0] - before[0], after[1] - before[1]], [1_000, 0]);
}
