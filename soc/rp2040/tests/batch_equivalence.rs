//! `run_until` must agree with the single-tick reference (`step_one`) at
//! dense tick boundaries. `run_until` may batch CPU-only ticks (DESIGN.md
//! §12 "バッチ実行"); these cases cover CPU-only stretches and every path
//! that must stop or refuse a batch: MMIO, SIO FIFO / core1 launch, DMA,
//! PIO, timer alarms + IRQ entry / exception return, WFE sleep, paced UART
//! RX, ADC / RTC deadlines, PWM, a clock-divided PIO SM, IRQ lines raised by
//! an external poke (one per settle source), host GPIO / debug-halt pokes,
//! sub-word MMIO writes, and dual core.

use mimop::debug::DebugTarget;
use mimop::time::Tick;
use mimop_rp2040::bus::WriteKind;
use mimop_rp2040::rtc::RTC_BASE;
use mimop_rp2040::snapshot::SnapshotRecorder;
use mimop_rp2040::system::Rp2040System;
use proptest::prelude::*;

const PROBES: [u32; 4] = [0x2001_0000, 0x2001_0004, 0x2001_0008, 0x2000_0100];

/// Debug-format every observable piece of system state that the batch path
/// could plausibly diverge on. SRAM is compared separately.
fn state(sys: &Rp2040System) -> String {
    let mut rec = SnapshotRecorder::new();
    rec.capture_with_probes(sys, "state", &PROBES);
    let p = &sys.periph;
    let mut s = format!(
        "{:?}\ncpu0 {:?}\ncpu1 {:?}\nnvic0 {:?}\nnvic1 {:?}\nhalt {:?}\n",
        rec.all(),
        sys.core0.cpu,
        sys.core1.cpu,
        sys.core0.scs.nvic,
        sys.core1.scs.nvic,
        sys.halt_reason(),
    );
    for (i, core) in [&sys.core0, &sys.core1].into_iter().enumerate() {
        s += &format!(
            "core{i} running {} wfe {} event {} exc_depth {} debug_halted {} entry_pending {}\n",
            core.is_running(),
            core.is_wfe_sleeping(),
            core.event_register(),
            core.active_exception_depth(),
            DebugTarget::is_halted(sys, i as u8),
            sys.is_exception_entry_pending(i),
        );
    }
    s += &format!(
        "sio {:?}\ntimer {:?}\nadc {:?}\nuart0 {:?}\nuart1 {:?}\nspi {:?} {:?}\ni2c {:?} {:?}\n",
        p.sio, p.timer, p.adc, p.uart0, p.uart1, p.spi0, p.spi1, p.i2c0, p.i2c1
    );
    s += &format!(
        "pwm {:?}\nrtc {:?}\nio_bank0 {:?}\nclocks {:?}\nstubs {:?}\ndma {:?}\n",
        p.pwm, p.rtc, p.io_bank0, p.clocks, p.stubs, sys.dma
    );
    s += &format!(
        "watchdog {:?}\npsm {:?}\nresets {:?}\nvreg {:?}\n",
        p.watchdog, p.psm, p.resets, p.vreg
    );
    // IO_BANK0 / CLOCKS / stub registers live in HashMaps: sort their
    // `{k: v, ..}` Debug entries so iteration order doesn't matter.
    let mut s = sort_map_entries(&s);
    s += &format!(
        "resolved {:?}\nbanks {:?} contention {}\npins {:#x}\n",
        sys.resolved_gpio,
        sys.bus.snapshot_bank_state(),
        sys.bus.contention_count(),
        sys.pin_levels(),
    );
    for (i, pio) in [&p.pio0, &p.pio1].into_iter().enumerate() {
        s += &format!(
            "pio{i} due {:?} out {:#x} oe {:#x} irq {:#x} {:#x}\n",
            pio.next_due(),
            pio.gpio_out(),
            pio.gpio_oe(),
            pio.read_reg(0x134),
            pio.read_reg(0x140)
        );
        for sm in 0..4 {
            s += &format!("  sm{sm} {:?}\n", pio.sm_snapshot(sm));
        }
        s += &format!(
            "  fdebug {:#x} irq_flags {:#x} sm {:?} fifo {:?} gpio_in {:#x}\n",
            pio.fdebug,
            pio.irq_flags,
            pio.sm,
            pio.fifo,
            pio.last_gpio_in(),
        );
    }
    s
}

/// Sort the entries of every innermost `{ .. }` group made only of
/// `number: number` pairs (a Debug-printed `HashMap<u32, u32>`).
fn sort_map_entries(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..=open]);
        rest = &rest[open + 1..];
        let Some(close) = rest.find(['{', '}']) else {
            continue;
        };
        if rest.as_bytes()[close] != b'}' {
            continue;
        }
        let body = rest[..close].trim();
        let parse = |kv: &str| -> Option<u64> {
            let (k, v) = kv.split_once(": ")?;
            v.parse::<u64>().ok()?;
            k.parse::<u64>().ok()
        };
        if body.is_empty() || !body.split(", ").all(|kv| parse(kv).is_some()) {
            continue;
        }
        let mut entries: Vec<(u64, &str)> = body
            .split(", ")
            .map(|kv| (parse(kv).unwrap(), kv))
            .collect();
        entries.sort();
        let joined: Vec<&str> = entries.iter().map(|e| e.1).collect();
        out.push(' ');
        out.push_str(&joined.join(", "));
        out.push(' ');
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}

fn assert_same(reference: &Rp2040System, candidate: &Rp2040System, what: &str) {
    assert_eq!(reference.current_tick, candidate.current_tick, "{what}");
    assert_eq!(state(reference), state(candidate), "{what}");
    #[cfg(feature = "profile")]
    {
        assert_eq!(
            reference.profile.total_steps, candidate.profile.total_steps,
            "{what}: total_steps"
        );
        assert_eq!(
            reference.profile.cpu_steps, candidate.profile.cpu_steps,
            "{what}: cpu_steps"
        );
        assert_eq!(
            reference.profile.cpu_stalls, candidate.profile.cpu_stalls,
            "{what}: cpu_stalls"
        );
        assert_eq!(
            reference.profile.dma_stalls, candidate.profile.dma_stalls,
            "{what}: dma_stalls"
        );
        assert_eq!(
            reference.profile.irq_checks, candidate.profile.irq_checks,
            "{what}: irq_checks"
        );
        assert_eq!(
            reference.profile.timer_settles, candidate.profile.timer_settles,
            "{what}: timer_settles"
        );
        assert_eq!(
            reference.profile.bus_reads, candidate.profile.bus_reads,
            "{what}"
        );
        assert_eq!(
            reference.profile.bus_writes, candidate.profile.bus_writes,
            "{what}"
        );
        assert_eq!(
            reference.profile.gpio_resolves, candidate.profile.gpio_resolves,
            "{what}"
        );
    }
    let a = reference.bus.sram();
    let b = candidate.bus.sram();
    for offset in (0..a.size()).step_by(4) {
        let addr = a.base() + offset as u32;
        assert_eq!(a.read32(addr), b.read32(addr), "{what}, addr {addr:#x}");
    }
}

/// Advance a continuously stepped reference and a `run_until` candidate to
/// a ladder of targets (including ones straddling the batch cap) and
/// compare full state at each.
fn compare(mut reference: Rp2040System, mut candidate: Rp2040System, targets: &[u64]) {
    for &target in targets {
        while reference.current_tick.0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("tick {target}"));
    }
}

const LADDER: [u64; 20] = [
    1, 2, 3, 7, 31, 63, 64, 65, 127, 128, 255, 256, 257, 512, 1024, 3000, 6000, 10_000, 15_000,
    40_000,
];

/// Recreate the candidate at every tick so each `run_until` call ends at a
/// different boundary (a batch window then ends exactly at each tick).
fn compare_every_tick(make: impl Fn() -> Rp2040System, ticks: u64) {
    let mut reference = make();
    let start = reference.current_tick.0;
    for tick in start + 1..=start + ticks {
        reference.step_one();
        let mut candidate = make();
        candidate.run_until(Tick(tick));
        assert_same(&reference, &candidate, &format!("every-tick {tick}"));
    }
}

/// Like [`compare_every_tick`], but only over the window `[from, to]`; the
/// reference is stepped from a fresh system up to `from` first.
fn compare_ticks(make: impl Fn() -> Rp2040System, from: u64, to: u64) {
    let mut reference = make();
    while reference.current_tick.0 < from && !reference.is_halted() {
        reference.step_one();
    }
    for tick in from..=to {
        if tick > from {
            reference.step_one();
        }
        let mut candidate = make();
        candidate.run_until(Tick(tick));
        assert_same(&reference, &candidate, &format!("window tick {tick}"));
    }
}

fn check(make: impl Fn() -> Rp2040System, every: u64) {
    compare(make(), make(), &LADDER);
    compare_every_tick(make, every);
}

fn load(code: &[u16], at: u32, sys: &mut Rp2040System) {
    let bytes: Vec<u8> = code.iter().flat_map(|hw| hw.to_le_bytes()).collect();
    sys.bus.sram_mut().load(at, &bytes);
}

/// Core 0 parked on `b .` in SRAM.
fn parked_loop() -> Rp2040System {
    let mut sys = Rp2040System::new();
    load(&[0xE7FE], 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.sp_main = 0x2004_0000;
    sys
}

#[test]
fn dma_fabric_and_control_blocks_match_step_one() {
    for dest in [
        0x5000_0078,
        0x5000_2040,
        0x5020_2048,
        0xd000_0000,
        0xe000_e010,
    ] {
        let make = || {
            let mut sys = parked_loop();
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &[1, 0, 0, 0, 0, 1, 0, 32]);
            let ctrl = 9 | (63 << 15);
            for (off, value) in [
                (0x44, 0x2000_0200),
                (0x50, ctrl | (1 << 11)),
                (0, 0x2000_0100),
                (4, dest),
                (8, 2),
                (12, ctrl | 16 | (1 << 5)),
            ] {
                sys.dma.write_reg(off, value, WriteKind::Normal);
            }
            sys
        };
        compare_every_tick(make, 8);
    }
}

#[test]
fn dma_chain_zero_and_abort_match_step_one() {
    for case in 0..3 {
        let make = || {
            let mut sys = parked_loop();
            sys.bus
                .sram_mut()
                .load(0x2000_0100, &0x1234_5678u32.to_le_bytes());
            sys.bus
                .sram_mut()
                .load(0x2000_0110, &0x8765_4321u32.to_le_bytes());
            let ctrl = 1 | (2 << 2) | (0x3f << 15);
            sys.dma.write_reg(0x40, 0x2000_0110, WriteKind::Normal);
            sys.dma.write_reg(0x44, 0x2000_0210, WriteKind::Normal);
            sys.dma.write_reg(0x48, 1, WriteKind::Normal);
            sys.dma.write_reg(0x50, ctrl | (1 << 11), WriteKind::Normal);
            sys.dma.write_reg(0, 0x2000_0100, WriteKind::Normal);
            sys.dma.write_reg(4, 0x2000_0200, WriteKind::Normal);
            sys.dma
                .write_reg(8, if case == 1 { 0 } else { 1 }, WriteKind::Normal);
            sys.dma.write_reg(12, ctrl | (1 << 11), WriteKind::Normal);
            if case == 2 {
                sys.dma.write_reg(0x444, 1, WriteKind::Normal);
            }
            sys
        };
        compare(make(), make(), &[1, 2, 3, 4, 5, 8, 16]);
        compare_every_tick(make, 8);
        let mut probe = make();
        probe.run_until(Tick(8));
        if case == 2 {
            assert_eq!(probe.bus.sram().read32(0x2000_0200), Some(0));
            assert_eq!(probe.dma.read_reg(0x444), 0);
        } else {
            assert_eq!(probe.bus.sram().read32(0x2000_0210), Some(0x8765_4321));
            assert_eq!(probe.dma.last_writer(), Some(1));
        }
    }
}

/// A fresh system starts with `gpio_dirty` set, so its first tick always
/// takes `step_one`. Tests that poke state from the host and want the very
/// next `run_until` tick to be a batch candidate settle that tick first.
fn settled(mut sys: Rp2040System) -> Rp2040System {
    sys.step_one();
    sys
}

#[test]
fn svc_enters_on_the_execution_tick_in_quiet_windows() {
    for dual_core in [false, true] {
        let make = || {
            let mut sys = if dual_core {
                dual(
                    &[0xBF00, 0xBF00, 0xBF00, 0xBF00, 0xBF00, 0xDF00, 0xE7FE],
                    &[0xE7FE],
                    |_| {},
                )
            } else {
                let mut sys = parked_loop();
                load(
                    &[0xBF00, 0xBF00, 0xBF00, 0xBF00, 0xBF00, 0xDF00, 0xE7FE],
                    0x2000_0000,
                    &mut sys,
                );
                sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
                sys
            };
            load(&[0x3001, 0x4770], 0x2000_0200, &mut sys);
            sys.bus
                .sram_mut()
                .load(0x2000_102c, &0x2000_0201u32.to_le_bytes());
            settled(sys)
        };
        let mut reference = make();
        let mut candidate = make();
        for _ in 1..6 {
            reference.step_one();
        }
        candidate.run_until(Tick(6));
        assert_eq!(reference.core0.cpu.pc, 0x2000_0200);
        assert_eq!(
            candidate.core0.cpu.pc, reference.core0.cpu.pc,
            "SVC entry tick, dual_core={dual_core}"
        );
        reference.step_one();
        candidate.run_until(Tick(7));
        assert_eq!(reference.core0.cpu.r[0], 1);
        assert_eq!(
            candidate.core0.cpu.r[0], reference.core0.cpu.r[0],
            "handler instruction tick, dual_core={dual_core}"
        );
        for _ in 7..10 {
            reference.step_one();
        }
        candidate.run_until(Tick(10));
        assert_same(&reference, &candidate, "SVC final state");
        assert!(candidate.batched_ticks() > 0);
    }
}

#[test]
fn core1_svc_enters_on_the_execution_tick_in_dual_quiet_window() {
    let make = || {
        let mut sys = dual(
            &[0xE7FE],
            &[0xBF00, 0xBF00, 0xBF00, 0xBF00, 0xBF00, 0xDF00, 0xE7FE],
            |_| {},
        );
        load(&[0x3001, 0x4770], 0x2000_0200, &mut sys);
        sys.bus
            .sram_mut()
            .load(0x2000_102c, &0x2000_0201u32.to_le_bytes());
        settled(sys)
    };
    let mut reference = make();
    let mut candidate = make();
    for _ in 1..6 {
        reference.step_one();
    }
    candidate.run_until(Tick(6));
    assert_eq!(reference.core1.cpu.pc, 0x2000_0200);
    assert_eq!(candidate.core1.cpu.pc, reference.core1.cpu.pc);
    reference.step_one();
    candidate.run_until(Tick(7));
    assert_eq!(reference.core1.cpu.r[0], 1);
    assert_eq!(
        candidate.core1.cpu.r[0], reference.core1.cpu.r[0],
        "core1 handler instruction tick"
    );
    for _ in 7..10 {
        reference.step_one();
    }
    candidate.run_until(Tick(10));
    assert_same(&reference, &candidate, "core1 SVC final state");
    assert!(candidate.fused_dual_ticks() > 0);
}

fn dma_channel(
    sys: &mut Rp2040System,
    channel: u32,
    src: u32,
    dst: u32,
    count: u32,
    size: u32,
    dreq: u32,
    increment: u32,
) {
    let base = channel * 0x40;
    sys.dma.write_reg(base, src, WriteKind::Normal);
    sys.dma.write_reg(base + 4, dst, WriteKind::Normal);
    sys.dma.write_reg(base + 8, count, WriteKind::Normal);
    sys.dma.write_reg(
        base + 12,
        1 | (size << 2) | increment | (dreq << 15),
        WriteKind::Normal,
    );
}

fn dma_copy() -> Rp2040System {
    let mut sys = settled(parked_loop());
    for i in 0..256 {
        sys.bus
            .sram_mut()
            .write32(0x2001_0000 + i * 4, i ^ 0x1234_5678);
    }
    dma_channel(
        &mut sys,
        0,
        0x2001_0000,
        0x2002_0000,
        256,
        2,
        0x3f,
        (1 << 4) | (1 << 5),
    );
    sys
}

#[test]
fn dma_memory_fuses_and_matches_each_tick() {
    compare_every_tick(dma_copy, 80);
    compare(dma_copy(), dma_copy(), &[2, 20, 128, 260, 300]);
    let mut probe = dma_copy();
    probe.run_until(Tick(150));
    assert!(
        probe.fused_ticks() > 100,
        "active DMA must use the fused loop"
    );
}

#[test]
fn dma_fifo_and_mmio_escape_equivalence() {
    for (dst, size, dreq) in [
        (0x5020_0010, 2, 0),    // PIO TXF, paced
        (0x5020_0010, 0, 0),    // native byte PIO TXF
        (0x4003_4000, 2, 0x3f), // UART DR
        (0x4003_4000, 0, 0x3f), // native byte UART DR
        (0x4003_c008, 2, 0x3f), // SPI DR
        (0x4001_4004, 2, 0x3f), // IO_BANK0
        (0x4001_4004, 1, 0x3f), // halfword RMW through IO_BANK0
        (0x5020_0000, 2, 0x3f), // PIO CTRL
        (0x5020_0000, 0, 0x3f), // byte RMW through PIO CTRL
    ] {
        let make = || {
            let mut sys = settled(parked_loop());
            sys.bus.sram_mut().write32(0x2001_0000, 0x55);
            dma_channel(&mut sys, 0, 0x2001_0000, dst, 3, size, dreq, 0);
            sys
        };
        compare_every_tick(make, 6);
        if matches!(dst, 0x4003_4000 | 0x4003_c008 | 0x4001_4004) {
            let mut probe = make();
            probe.run_until(Tick(6));
            assert!(
                probe.batch_exits() > 0,
                "DMA destination {dst:#x} must escape"
            );
        }
    }
}

#[test]
fn dma_completion_irq_and_sleep_equivalence() {
    for (irq, nvic) in [(false, false), (true, false), (true, true)] {
        let make = || {
            let mut sys = settled(parked_loop());
            dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 3, 2, 0x3f, 0);
            if irq {
                sys.dma.write_reg(0x404, 1, WriteKind::Normal);
                if nvic {
                    sys.core0.scs.nvic.write_reg(0xE000_E100, 1 << 11);
                }
            }
            sys
        };
        compare_every_tick(make, 8);
        let mut probe = make();
        probe.run_until(Tick(8));
        if irq {
            assert!(
                probe.batch_exits() > 0,
                "enabled DMA completion must escape"
            );
        } else {
            assert!(
                probe.fused_ticks() > 0,
                "DMA completion without IRQ stays fused"
            );
        }
    }
}

#[test]
fn dma_subword_reads_and_pio_control_escape() {
    for (source, size) in [
        (0x5020_0020, 0), // PIO RXF byte pop
        (0x5020_0020, 1), // PIO RXF halfword pop
        (0x5020_0004, 0), // PIO FSTAT is non-FIFO MMIO, even for byte reads
        (0x4003_4000, 0), // UART DR byte read
        (0x4003_4000, 1), // UART DR halfword read
    ] {
        let make = || {
            let mut sys = settled(parked_loop());
            if source == 0x5020_0020 {
                sys.periph.pio0.fifo[0].rx_push(0x1234_5678);
            }
            dma_channel(&mut sys, 0, source, 0x2002_0000, 2, size, 0x3f, 0);
            sys
        };
        compare_every_tick(make, 5);
        if source == 0x5020_0004 {
            let mut probe = make();
            probe.run_until(Tick(5));
            assert!(probe.batch_exits() > 0, "PIO status read must escape");
        }
    }
    let make = || {
        let mut sys = settled(parked_loop());
        pio_program(&mut sys, 0, &[0xe001, 0xe000], 1);
        sys.periph
            .pio0
            .write_reg(0, 0, WriteKind::Normal, sys.current_tick);
        sys.bus.sram_mut().write32(0x2001_0000, 1);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x5020_0000, 1, 2, 0x3f, 0);
        sys
    };
    compare_every_tick(make, 5);
    let mut probe = make();
    probe.run_until(Tick(5));
    assert!(probe.batch_exits() > 0);
}

#[test]
fn dma_escape_on_first_window_slot() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.bus.sram_mut().write32(0x2001_0000, 0x55);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x4003_4000, 1, 2, 0x3f, 0);
        sys
    };
    compare_every_tick(make, 4);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 2));
    assert!(probe.batch_exits() > 0);
}

#[test]
fn dma_irq_completion_with_both_cores_asleep() {
    let make = || {
        let mut sys = dual(&[0xbf20, 0xe7fe], &[0xbf20, 0xe7fe], |_| {});
        sys.step_one();
        assert!(sys.core0.is_wfe_sleeping() && sys.core1.is_wfe_sleeping());
        sys.bus.sram_mut().write32(0x2001_0000, 0x1234_5678);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 1, 2, 0x3f, 0);
        sys.dma.write_reg(0x404, 1, WriteKind::Normal);
        sys
    };
    compare_every_tick(make, 4);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 2));
    assert!(probe.batch_exits() > 0);
    assert_ne!(probe.dma.ints0(), 0);
}

#[test]
fn dma_firmware_fuses() {
    for name in ["dma_ws2812", "dma_memcpy_loop"] {
        let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name) else {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{name}: toolchain unavailable"
            ));
            continue;
        };
        compare_every_tick(|| elf_system(&elf), 300);
        compare(elf_system(&elf), elf_system(&elf), &[3_000, 10_000, 40_000]);
        let mut probe = elf_system(&elf);
        probe.run_until(Tick(300_000));
        assert!(
            probe.fused_ticks() > 150_000,
            "{name}: {} fused ticks",
            probe.fused_ticks()
        );
    }
}

// RP2040 §2.13. A processor in reset executes nothing, like a sleeping one.
#[test]
fn dma_batches_while_the_psm_holds_both_processors() {
    let name = "dma_psm_held";
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name) else {
        mimop_testkit::toolchain::require_toolchain_or_skip(name);
        return;
    };
    let mut probe = elf_system(&elf);
    while probe.core0.is_running() {
        probe.step_one();
    }
    let start = probe.current_tick.0;
    compare(
        elf_system(&elf),
        elf_system(&elf),
        &[start - 1, start + 1, start + 300, start + 20_000],
    );
    let before = probe.batched_ticks();
    probe.run_until(Tick(start + 100_000));
    let batched = probe.batched_ticks() - before;
    assert!(batched > 90_000, "{batched} batched ticks");
}

// The remaining blocks run on while processor 0 is in reset, until DMA releases it.
#[test]
fn held_processor_windows_match_step_one() {
    for (pio, core1) in [(false, false), (true, false), (false, true), (true, true)] {
        let boot = |alarm_irq: u32| {
            let mut sys = if pio { toggling_pio() } else { parked_loop() };
            if core1 {
                sys.launch_core1(0x2000_0001, 0x2003_0000, 0x2000_0000);
            }
            sys.periph.timer.write(Tick(0), 0x38, alarm_irq);
            sys.periph.timer.write(Tick(0), 0x10, 20);
            for (i, v) in [1 << 15, 0].into_iter().enumerate() {
                sys.bus.sram_mut().write32(0x2001_0000 + 4 * i as u32, v);
            }
            dma_channel(&mut sys, 0, 0x2001_0000, 0x4001_0004, 1, 2, 0x3f, 0);
            sys
        };
        let mut held = boot(0);
        held.step_one();
        assert!(!held.core0.is_running());
        let start = held.current_tick.0;
        let before = held.batched_ticks();
        held.run_until(Tick(start + 20_000));
        let batched = held.batched_ticks() - before;
        assert!(batched > 15_000, "pio {pio} core1 {core1}: {batched}");
        for alarm_irq in [0, 1] {
            let make = || boot(alarm_irq);
            let release = || {
                let mut sys = make();
                sys.run_until(Tick(start + 3_000));
                dma_channel(&mut sys, 0, 0x2001_0004, 0x4001_0004, 1, 2, 0x3f, 0);
                sys
            };
            compare(
                make(),
                make(),
                &[start, start + 1, start + 400, start + 9_000],
            );
            compare(
                release(),
                release(),
                &[start + 3_001, start + 3_010, start + 6_000],
            );
            let mut sys = release();
            sys.run_until(Tick(start + 3_010));
            assert!(sys.core0.is_running());
        }
    }
}

#[test]
fn dma_uart_escape_short_batch_backoff() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.periph.uart0.write(0x030, 1 | (1 << 8));
        sys.periph.uart0.write(0x02c, 1 << 4);
        sys.periph.uart0.write(0x048, 1 << 1);
        for i in 0..32 {
            sys.bus.sram_mut().write8(0x2001_0000 + i, i as u8);
        }
        dma_channel(&mut sys, 0, 0x2001_0000, 0x4003_4000, 32, 0, 20, 1 << 4);
        sys
    };
    let start = make().current_tick.0;
    compare(
        make(),
        make(),
        &[start + 2, start + 8, start + 16, start + 32],
    );
    let mut probe = make();
    probe.run_until(Tick(start + 32));
    // Every write escapes; backoff must avoid opening a window for each one.
    assert!(probe.batch_exits() > 0);
    assert!(probe.batch_exits() < 16, "{} exits", probe.batch_exits());
}

#[test]
fn dma_pio_paced_and_routed_fifo() {
    for routed in [false, true] {
        let make = || {
            let mut sys = settled(parked_loop());
            if !routed {
                pio_program(&mut sys, 0, &[0x80a0, 0x6001], 1); // PULL; OUT pins,1
            }
            if routed {
                sys.periph
                    .pio0
                    .write_reg(0x12c, 1 << 8, WriteKind::Normal, sys.current_tick);
            }
            for i in 0..64 {
                sys.bus.sram_mut().write32(0x2001_0000 + i * 4, i);
            }
            dma_channel(&mut sys, 0, 0x2001_0000, 0x5020_0010, 64, 2, 0, 1 << 4);
            sys
        };
        compare_every_tick(make, 100);
        let mut probe = make();
        probe.run_until(Tick(200));
        if routed {
            assert!(probe.batch_exits() > 0, "routed FIFO must escape");
        } else {
            assert!(probe.fused_ticks() > 100, "paced DMA and PIO must fuse");
        }
    }
}

#[test]
fn dma_pio_rx_and_two_dreq_channels() {
    let make = || {
        let mut sys = settled(parked_loop());
        pio_program(&mut sys, 0, &[0x4001, 0x8020], 1); // IN pins,1; PUSH block
        for i in 0..16 {
            sys.bus.sram_mut().write32(0x2001_0000 + i * 4, i);
        }
        dma_channel(&mut sys, 0, 0x5020_0020, 0x2002_0000, 16, 2, 4, 1 << 5);
        dma_channel(&mut sys, 1, 0x2001_0000, 0x5020_0010, 16, 2, 0, 1 << 4);
        sys
    };
    compare_every_tick(make, 100);
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.fused_ticks() > 50);
}

#[test]
fn dma_waiting_channels_rearm_after_pio_step() {
    let make = || {
        let mut sys = settled(parked_loop());
        // RX DREQ starts low. IN/PUSH makes it high after the DMA slot.
        pio_program(&mut sys, 0, &[0x4001, 0x8020], 1);
        dma_channel(&mut sys, 0, 0x5020_0020, 0x2002_0000, 8, 2, 4, 1 << 5);
        // A second waiting channel has a different PIO DREQ.
        dma_channel(&mut sys, 1, 0x5020_0024, 0x2002_0100, 8, 2, 5, 1 << 5);
        sys
    };
    compare_every_tick(make, 40);
}

#[test]
fn dma_waiting_on_spi_dreq_while_pio_steps() {
    let make = || {
        let mut sys = settled(parked_loop());
        pio_program(&mut sys, 0, &[0xe001], 1);
        // SPI0 TX DREQ remains low without TXDMAE, regardless of FIFO space.
        dma_channel(&mut sys, 0, 0x2001_0000, 0x4003_c008, 8, 2, 16, 0);
        sys
    };
    compare_every_tick(make, 40);
}

#[test]
fn dma_waiting_during_quiet_cpu_pio_fifo_accesses() {
    for (code, address, dreq) in [
        (&[0x6008u16, 0xe7fd][..], 0x5020_0010, 0), // TXF push deasserts TX DREQ
        (&[0x6808u16, 0xe7fd][..], 0x5020_0020, 4), // RXF pop deasserts RX DREQ
    ] {
        let make = || {
            let mut sys = settled(parked_loop());
            load(code, 0x2000_0000, &mut sys);
            sys.core0.cpu.pc = 0x2000_0000;
            sys.core0.cpu.r[0] = 0x1234;
            sys.core0.cpu.r[1] = address;
            if dreq == 0 {
                for word in 0..3 {
                    sys.periph.pio0.fifo[0].tx_push(word);
                }
            } else {
                sys.periph.pio0.fifo[0].rx_push(0x99);
            }
            dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 8, 2, dreq, 0);
            sys
        };
        compare_every_tick(make, 30);
    }
}

#[test]
fn dma_cpu_bank_contention_and_reads() {
    for (code, cpu_address) in [
        (&[0x6008u16, 0xe7fd][..], 0x2001_0000), // overwrite source; DMA stalls
        (&[0x6008, 0xe7fd], 0x2002_0000),        // overwrite destination; DMA stalls
        (&[0x6808, 0xe7fd], 0x2002_0000),        // read destination before DMA write
    ] {
        let make = || {
            let mut sys = settled(parked_loop());
            load(code, 0x2000_0000, &mut sys);
            sys.core0.cpu.pc = 0x2000_0000;
            sys.core0.cpu.r[0] = 0xfeed;
            sys.core0.cpu.r[1] = cpu_address;
            dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 80, 2, 0x3f, 0);
            sys
        };
        compare_every_tick(make, 40);
        let mut probe = make();
        probe.run_until(Tick(90));
        assert!(probe.fused_ticks() > 30);
        #[cfg(feature = "profile")]
        if code[0] == 0x6008 {
            assert!(probe.profile.dma_stalls > 0);
        }
    }
}

#[test]
fn dma_single_core_slow_exit() {
    for code in [[0xbf40u16, 0xe7fd], [0xbf20, 0xe7fd]] {
        let make = || {
            let mut sys = settled(parked_loop());
            load(&code, 0x2000_0000, &mut sys);
            sys.core0.cpu.pc = 0x2000_0000;
            dma_channel(&mut sys, 0, 0x2001_0000, 0x4003_4000, 50, 2, 0x3f, 0);
            sys
        };
        compare_every_tick(make, 30);
        let mut probe = make();
        probe.run_until(Tick(30));
        assert!(probe.batch_exits() > 0);
    }
}

#[test]
fn dma_dual_core_bank_contention() {
    for dma_writes_shared_bank in [false, true] {
        let make = |contended: bool| {
            let mut sys = dual(&[0x6008, 0xe7fd], &[0x6008, 0xe7fd], |s| {
                s.core0.cpu.r[0] = 0xaaaa;
                s.core1.cpu.r[0] = 0xbbbb;
                s.core0.cpu.r[1] = if contended {
                    if dma_writes_shared_bank {
                        0x2002_0004
                    } else {
                        0x2001_0004
                    }
                } else {
                    0x2004_0004
                };
                s.core1.cpu.r[1] = if contended {
                    if dma_writes_shared_bank {
                        0x2002_0014
                    } else {
                        0x2002_0008
                    }
                } else {
                    0x2004_1008
                };
            });
            for i in 0..64u32 {
                sys.bus.sram_mut().write32(0x2001_0004 + i * 4, i + 1);
            }
            dma_channel(
                &mut sys,
                0,
                0x2001_0004,
                0x2002_0000,
                64,
                2,
                0x3f,
                (1 << 4) | (1 << 5),
            );
            sys
        };
        check(|| make(true), 60);
        let mut contended = make(true);
        let mut clear = make(false);
        contended.run_until(Tick(60));
        clear.run_until(Tick(60));
        assert!(
            contended.dma.read_reg(0) < clear.dma.read_reg(0),
            "DMA must stall on a CPU-owned bank: writes_shared_bank={dma_writes_shared_bank}, read pointers {:#x} vs {:#x}",
            contended.dma.read_reg(0),
            clear.dma.read_reg(0)
        );
        #[cfg(feature = "profile")]
        {
            assert!(contended.profile.dma_stalls > 0);
            if dma_writes_shared_bank {
                assert!(contended.profile.cpu_stalls > 0);
            }
        }
    }
}

#[test]
fn dma_code_write_flushes_fused_decode() {
    let make = || {
        let mut sys = settled(parked_loop());
        load(&[0x3001, 0xe7fd], 0x2000_0000, &mut sys); // ADDS r0,#1; B back
        sys.core0.cpu.pc = 0x2000_0000;
        sys.bus.sram_mut().write32(0x2001_0000, 0xe7fd_3002); // ADDS r0,#2
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2000_0000, 1, 2, 0x3f, 0);
        sys
    };
    compare_every_tick(make, 12);
    let mut probe = make();
    probe.run_until(Tick(12));
    assert!(probe.core0.cpu.r[0] >= 8);
    assert_eq!(probe.bus.sram().read16(0x2000_0000), Some(0x3002));
}

#[test]
fn dma_overwrites_next_fetched_instruction() {
    for dual_core in [false, true] {
        let make = || {
            let mut sys = if dual_core {
                dual(&[0x3001, 0x3001, 0xe7fe], &[0xe7fe], |_| {})
            } else {
                let mut sys = settled(parked_loop());
                load(&[0x3001, 0x3001, 0xe7fe], 0x2000_0000, &mut sys);
                sys.core0.cpu.pc = 0x2000_0000;
                sys
            };
            sys.bus.sram_mut().write16(0x2001_0000, 0x3002);
            dma_channel(&mut sys, 0, 0x2001_0000, 0x2000_0002, 1, 1, 0x3f, 0);
            sys
        };
        compare_every_tick(make, 8);
        let mut probe = make();
        probe.run_until(Tick(8));
        assert_eq!(probe.bus.sram().read16(0x2000_0002), Some(0x3002));
        assert_eq!(probe.core0.cpu.r[0], 3, "dual_core={dual_core}");
    }
}

#[test]
fn dma_dual_core_and_sleeping_cores() {
    for (case, (core0, core1)) in [
        (&[0xe7feu16][..], &[0xe7feu16][..]),
        (&[0xbf20, 0xe7fe], &[0xe7fe]),
        (&[0xbf20, 0xe7fe], &[0xbf20, 0xe7fe]),
        (&[0xbf40, 0xbf20, 0xe7fd], &[0xbf20, 0xe7fe]),
        (&[0xe7fe], &[0x6008, 0xe7fe]),
    ]
    .into_iter()
    .enumerate()
    {
        let make = || {
            let mut sys = dual(core0, core1, |_| {});
            sys.core1.cpu.r[0] = 1;
            sys.core1.cpu.r[1] = 0xd000_0014;
            sys.bus.sram_mut().write32(0x2001_0000, 0x1234_5678);
            dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 100, 2, 0x3f, 0);
            sys
        };
        compare_every_tick(make, 30);
        let mut probe = make();
        probe.run_until(Tick(60));
        assert_eq!(probe.bus.sram().read32(0x2002_0000), Some(0x1234_5678));
        if case != 2 {
            assert!(
                probe.fused_dual_ticks() > 0,
                "case {case}: dual core DMA must fuse"
            );
        }
    }
}

fn elf_system(elf: &[u8]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    sys.load_elf(elf).unwrap();
    sys
}

#[test]
fn cpu_only_loop() {
    check(parked_loop, 300);
}

#[test]
fn execute_never_fetch_matches_step_one() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.periph.sio.write(1, 0x054, 0xBF00_BF00); // A fetch from FIFO_RD would pop this.
        sys.step_one(); // Latch the level IRQ before the fetch window.
        sys.core0.cpu.pc = 0xD000_0058;
        sys
    };
    compare_every_tick(make, 3);
    let mut probe = make();
    probe.run_until(Tick(probe.current_tick.0 + 2));
    assert_eq!(probe.core0.cpu.ipsr, 3);
    assert_eq!(probe.periph.sio.read(0, 0x050) & 1, 1);
    assert!(probe.fused_ticks() > 0);
}

#[test]
fn asm_firmware() {
    for name in [
        "blink_simple",
        "blink_toggle",
        "store42",
        "minimal",
        "timer_irq",
        "decode_thrash",
        "cold_code",
        "mpu_loop",
        "multicore_simple",
        "dualcore_idle",
        "dualcore_contention",
    ] {
        let Some(elf) = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name) else {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{name}: toolchain unavailable"
            ));
            continue;
        };
        eprintln!("{name}");
        check(|| elf_system(&elf), 400);
    }
}

#[test]
fn c_firmware() {
    for name in [
        "bare_blink",
        "pio_blink",
        "pio_loopback",
        "dma_memcpy",
        "arith_loop",
        "dualcore_compute",
        "dualcore_pio",
        "dma_uart_tx",
        "dma_pio_tx",
        "uart_dual_echo",
        "sdk_mc_launch",
        "dualcore_pio_uart",
        "dualcore_fifo_wait",
        "dma_pio_uart",
    ] {
        let Some(elf) = (if name == "sdk_mc_launch" {
            mimop_testkit::firmware::build_pico_sdk_mc_launch(
                env!("CARGO_MANIFEST_DIR"),
                mimop_testkit::firmware::PicoSdkPlatform::Rp2040,
            )
        } else {
            mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name)
        }) else {
            continue;
        };
        eprintln!("{name}");
        check(|| elf_system(&elf), 400);
        if name == "pio_blink" {
            let mut probe = elf_system(&elf);
            probe.run_until(Tick(40_000));
            assert!(
                probe.batched_ticks() > 0,
                "pio_blink batches while SM0 runs"
            );
            assert!(
                probe.fused_ticks() > 20_000,
                "pio_blink must fuse PIO ticks"
            );
        }
    }
}

fn pio_program(sys: &mut Rp2040System, block: usize, program: &[u16], divider: u32) {
    let now = sys.current_tick;
    let pio = if block == 0 {
        &mut sys.periph.pio0
    } else {
        &mut sys.periph.pio1
    };
    for (i, &instruction) in program.iter().enumerate() {
        pio.write_reg(
            0x048 + 4 * i as u32,
            instruction as u32,
            WriteKind::Normal,
            now,
        );
    }
    pio.write_reg(0x0C8, divider << 16, WriteKind::Normal, now);
    pio.write_reg(
        0x0CC,
        (program.len() as u32 - 1) << 12,
        WriteKind::Normal,
        now,
    );
    pio.write_reg(0x0DC, 1 << 26, WriteKind::Normal, now); // SET_BASE=0, SET_COUNT=1
    pio.write_reg(0x0D8, 0xE081, WriteKind::Normal, now); // SET PINDIRS, 1
    pio.write_reg(0x000, 1, WriteKind::Normal, now);
}

fn toggling_pio() -> Rp2040System {
    pio_with_code(&[0xE7FE])
}

fn pio_with_code(code: &[u16]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.sp_main = 0x2004_0000;
    sys = settled(sys);
    sys.write_io_bank0(0x4001_4004, 6); // GPIO0 FUNCSEL = PIO0
    pio_program(&mut sys, 0, &[0xE001, 0xE000], 1);
    sys.step_one(); // settle the host IO_BANK0 write
    sys
}

#[test]
fn pio_every_tick_batches_and_matches() {
    let mut probe = toggling_pio();
    probe.run_until(Tick(2_000));
    assert!(probe.batched_ticks() > 0, "clkdiv=1 PIO must batch");
    assert!(probe.fused_ticks() > 1_800, "quiet PIO ticks must fuse");
    check(toggling_pio, 400);
}

#[test]
fn idle_spin_pio_mid_window_and_cached_entry() {
    for warmup in [2, 20] {
        let make = || {
            let mut sys = parked_loop();
            let mut code = [0x3001; 17];
            code[16] = 0xe7fe;
            load(&code, 0x2000_0000, &mut sys);
            sys.write_io_bank0(0x4001_4004, 6);
            pio_program(&mut sys, 0, &[0xe001, 0xe000], 1);
            for _ in 0..warmup {
                sys.step_one();
            }
            assert_eq!(sys.core0.cpu.pc, 0x2000_0000 + 2 * warmup.min(16) as u32);
            sys
        };
        compare_ticks(make, warmup, warmup + 64);
    }
}

#[test]
fn idle_spin_pio_window_boundaries() {
    for (program, divider) in [
        (&[0xe001, 0xe000][..], 0x0001_0000),
        (&[0xe001, 0xe000], 0x0003_ad00),
        (&[0x80a0], 0x0001_0000),
    ] {
        let make = || {
            let mut sys = settled(parked_loop());
            sys.write_io_bank0(0x4001_4004, 6);
            pio_program(&mut sys, 0, program, 1);
            sys.periph
                .pio0
                .write_reg(0xc8, divider, WriteKind::Normal, sys.current_tick);
            sys.step_one();
            sys
        };
        let mut reference = make();
        let mut candidate = make();
        for span in [53, 127, 511] {
            let start = candidate.current_tick.0;
            let fused = candidate.fused_ticks();
            for _ in 0..span {
                reference.step_one();
            }
            let due = reference.periph.pio0.next_due().unwrap();
            while reference.current_tick < due {
                reference.step_one();
            }
            candidate.run_until(due);
            assert_same(&reference, &candidate, "exclusive PIO deadline");
            assert_eq!(candidate.fused_ticks() - fused, due.0 - start);
            assert_eq!(candidate.poll_ff_ticks(), 0);
            reference.step_one();
            candidate.run_until(Tick(due.0 + 1));
            assert_same(&reference, &candidate, "after PIO deadline");
        }
    }
}

#[test]
fn idle_spin_wait_external_input() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 6);
        // WAIT 1 GPIO 2, SET high, WAIT 0 GPIO 2, SET low.
        pio_program(&mut sys, 0, &[0x2082, 0xe001, 0x2002, 0xe000], 1);
        sys.step_one();
        sys
    };
    let mut reference = make();
    let mut candidate = make();
    for input in [0, 4, 0, 4] {
        reference.set_gpio_input(input);
        candidate.set_gpio_input(input);
        for _ in 0..67 {
            reference.step_one();
        }
        candidate.run_until(reference.current_tick);
        assert_same(&reference, &candidate, "external WAIT");
        assert_eq!(candidate.pin_levels() & 1, input >> 2);
    }
}

#[test]
fn idle_spin_pio_timer_irq() {
    let make = || {
        let mut sys = wfe_timer_irq();
        load(&[0xe7fe], 0x2000_0000, &mut sys);
        sys.write_io_bank0(0x4001_4004, 6);
        pio_program(&mut sys, 0, &[0xe001, 0xe000], 1);
        sys
    };
    compare(make(), make(), &[251, 374, 375, 376, 377, 385, 512]);
    let mut probe = make();
    probe.run_until(Tick(512));
    assert!(probe.fused_ticks() > 240);
    assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(1));
}

#[test]
fn pio1_only_inline_window() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 7); // GPIO0 FUNCSEL = PIO1
        pio_program(&mut sys, 1, &[0xE001, 0xE000], 1);
        sys.step_one();
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(300));
    assert!(probe.batched_ticks() > 0);
    let pc = probe.periph.pio1.sm[0].pc;
    probe.step_one();
    assert_ne!(probe.periph.pio1.sm[0].pc, pc); // SM still executes each tick
    check(make, 300);
}

#[test]
fn pio_gpio_feedback_and_cross_block() {
    let feedback = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 6);
        // SET high, WAIT high on own pin, IN pin, SET low, WAIT low.
        pio_program(&mut sys, 0, &[0xE001, 0x20A0, 0x4001, 0xE000, 0x2020], 1);
        sys.step_one();
        sys
    };
    let mut probe = feedback();
    probe.run_until(Tick(2_000));
    assert!(probe.batched_ticks() > 0);
    check(feedback, 400);

    let cross = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 6); // PIO0 drives shared GPIO0
        pio_program(&mut sys, 0, &[0xE001, 0xE000], 1);
        pio_program(&mut sys, 1, &[0x20A0, 0x4001, 0x2020, 0x4001], 3);
        sys.step_one();
        sys
    };
    let mut probe = cross();
    probe.run_until(Tick(2_000));
    assert!(probe.batched_ticks() > 0);
    assert!(probe.fused_ticks() > 1_800);
    assert_eq!(probe.poll_ff_ticks(), 0);
    check(cross, 400);
}

#[test]
fn pio_fractional_blocks_drive_separate_pins() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 6);
        sys.write_io_bank0(0x4001_400c, 7); // GPIO1 belongs to PIO1
        pio_program(&mut sys, 0, &[0xE001, 0xE000], 1);
        pio_program(&mut sys, 1, &[0xE001, 0xE000], 2);
        let now = sys.current_tick;
        sys.periph
            .pio0
            .write_reg(0x0C8, 0x0001_8000, WriteKind::Normal, now);
        sys.periph
            .pio1
            .write_reg(0x0C8, 0x0002_4000, WriteKind::Normal, now);
        sys.periph
            .pio1
            .write_reg(0x0DC, (1 << 26) | (1 << 5), WriteKind::Normal, now);
        sys.step_one();
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(300));
    assert!(probe.fused_ticks() > 200);
    check(make, 300);
}

#[test]
fn pio_oe_only_changes_are_resolved() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 6);
        pio_program(&mut sys, 0, &[0xE081, 0xE080], 1); // SET PINDIRS 1, 0
        sys.step_one();
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(300));
    assert!(probe.fused_ticks() > 200);
    check(make, 100);
}

#[test]
fn pio_first_fused_resolve_sees_host_gpio_pokes() {
    let make = || {
        let mut sys = pio_with_code(&[0xE7FE]);
        // These public-field writes do not set gpio_dirty. The first PIO
        // step in a new window must still observe them.
        sys.periph.sio.gpio.set_out_bits(1 << 1);
        sys.periph.sio.gpio.set_oe_bits(1 << 1);
        sys.periph.io_bank0.write(0x4001_4004, 5); // GPIO0 now SIO
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.fused_ticks() > 50);
    check(make, 100);
}

#[test]
fn pio_first_fused_resolve_refreshes_stale_input_with_unchanged_outputs() {
    // The SM rewrites the same level every cycle, so PIO out/oe never change.
    // Stale host pokes of the resolved input and SIO GPIO_IN must still be
    // overwritten by the first in-loop resolve, as step_one does.
    let make = || {
        let mut sys = Rp2040System::new();
        load(&[0xE7FE], 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys = settled(sys);
        sys.write_io_bank0(0x4001_4004, 6);
        pio_program(&mut sys, 0, &[0xE001], 1);
        sys.step_one();
        sys.step_one();
        sys.resolved_gpio.set_input(0x0dea_d000);
        sys.periph.sio.gpio.set_input(0x0bad_0000);
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.fused_ticks() > 50);
    check(make, 100);
}

#[test]
fn pio_cross_block_input_samples_resolved_output() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 6);
        pio_program(&mut sys, 0, &[0xE001, 0xE000], 1);
        pio_program(&mut sys, 1, &[0x20A0, 0x4001, 0x2020, 0x4001], 2);
        let now = sys.current_tick;
        sys.periph
            .pio1
            .write_reg(0x0C8, 0x0002_8000, WriteKind::Normal, now);
        sys.step_one();
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(300));
    assert!(probe.fused_ticks() > 200);
    check(make, 300);
}

#[test]
fn pio_stalls_and_routed_irq() {
    for program in [[0x80A0u16], [0xC020u16]] {
        // PULL block; IRQ WAIT 0
        let make = || {
            let mut sys = settled(parked_loop());
            pio_program(&mut sys, 0, &program, 1);
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(2_000));
        assert!(probe.batched_ticks() > 0);
        assert!(probe.fused_ticks() > 1_800, "stalled PIO must fuse");
        if program[0] == 0x80A0 {
            assert_ne!(probe.periph.pio0.read_reg(0x008) & (1 << 24), 0); // FDEBUG TXSTALL
        }
        check(make, 400);
    }
    let routed = || {
        let mut sys = settled(parked_loop());
        pio_program(&mut sys, 0, &[0xC000], 1); // IRQ SET 0
        sys.periph
            .pio0
            .write_reg(0x12C, 1 << 8, WriteKind::Normal, sys.current_tick); // IRQ0_INTE: SM0 IRQ flag
        sys
    };
    let mut probe = routed();
    probe.run_until(Tick(2_000));
    assert_eq!(
        probe.batched_ticks(),
        0,
        "routed IRQ keeps PIO deadline barrier"
    );
    check(routed, 400);
}

#[test]
fn pio_cpu_mmio_and_sleep() {
    for (code, addr) in [
        (&[0x6808u16, 0xE7FD][..], 0xD000_0004), // SIO GPIO_IN
        (&[0x6008u16, 0xE7FD][..], 0x5020_0010), // PIO TXF0
        (&[0x6808u16, 0xE7FD][..], 0x5020_0020), // PIO RXF0
        (&[0x6808u16, 0xE7FD][..], 0x5020_0004), // PIO FSTAT
    ] {
        let make = || {
            let mut sys = pio_with_code(code);
            sys.core0.cpu.r[1] = addr;
            sys.core0.cpu.pc = 0x2000_0000;
            sys
        };
        check(make, 200);
    }
    let sleeping = || {
        let mut sys = pio_with_code(&[0xE7FE]);
        load(&[0xBF20, 0xE7FD], 0x2000_0000, &mut sys); // WFE; B <WFE>
        sys.core0.cpu.pc = 0x2000_0000;
        sys
    };
    let mut probe = sleeping();
    probe.run_until(Tick(2_000));
    assert!(probe.core0.is_wfe_sleeping());
    assert!(probe.batched_ticks() > 0);
    assert!(probe.fused_ticks() > 0, "WFE must exit the fused loop");
    check(sleeping, 400);
    // Core 0 already asleep (WFE ran during setup) when the window opens.
    let asleep = || {
        let mut sys = pio_with_code(&[0xBF20, 0xE7FD]); // WFE; B <WFE>
        sys.core0.cpu.pc = 0x2000_0000;
        sys
    };
    check(asleep, 400);
}

#[test]
fn pio_fused_slow_exit_and_gpio_mmio() {
    let sev = || {
        let mut sys = pio_with_code(&[0xBF40, 0xE7FD]); // SEV; B <SEV>
        sys.core0.cpu.pc = 0x2000_0000;
        sys
    };
    let mut probe = sev();
    probe.run_until(Tick(300));
    assert!(
        probe.fused_ticks() > 100,
        "SEV must use the fused slow exit"
    );
    check(sev, 200);

    let gpio = || {
        let mut sys = pio_with_code(&[0xE7FE]);
        load(&[0x6008, 0x681A, 0xE7FC], 0x2000_0000, &mut sys); // STR r0,[r1]; LDR r2,[r3]; repeat
        sys.core0.cpu.r[0] = 2; // SIO drives GPIO1 while PIO toggles GPIO0.
        sys.core0.cpu.r[1] = 0xD000_0010; // SIO GPIO_OUT
        sys.core0.cpu.r[3] = 0xD000_0004; // SIO GPIO_IN
        sys.core0.cpu.pc = 0x2000_0000;
        sys
    };
    let mut probe = gpio();
    probe.run_until(Tick(300));
    assert!(probe.fused_ticks() > 50, "branch ticks must fuse");
    check(gpio, 200);
}

#[test]
fn pio_fifo_mmio_while_sm_consumes_and_produces() {
    for tx in [true, false] {
        let make = || {
            let mut sys = settled(parked_loop());
            if tx {
                pio_program(&mut sys, 0, &[0x80A0, 0x6001], 1); // PULL block; OUT pins,1
                load(&[0x6008, 0x681A, 0xE7FC], 0x2000_0000, &mut sys);
                sys.core0.cpu.r[1] = 0x5020_0010; // TXF0
                sys.core0.cpu.r[0] = 1;
            } else {
                pio_program(&mut sys, 0, &[0x4001, 0x8020], 1); // IN pins,1; PUSH block
                load(&[0x6808, 0x681A, 0xE7FC], 0x2000_0000, &mut sys);
                sys.core0.cpu.r[1] = 0x5020_0020; // RXF0
            }
            sys.core0.cpu.r[3] = 0x5020_0004; // FSTAT
            sys.core0.cpu.pc = 0x2000_0000;
            sys
        };
        check(make, 300);
    }
}

#[test]
fn pio_with_two_cores() {
    let make = || {
        let mut sys = dual(&[0xE7FE], &[0xE7FE], |_| {});
        sys = settled(sys);
        sys.write_io_bank0(0x4001_4004, 6);
        pio_program(&mut sys, 0, &[0xE001, 0xE000], 1);
        sys.step_one();
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(2_000));
    assert!(probe.batched_ticks() > 0);
    check(make, 400);
}

/// Core 0 sleeps in a WFE loop; timer alarms 0 and 1 (IRQ 0/1) wake it via
/// exception entry, the handler acknowledges both alarms, bumps a counter
/// at 0x2001_0000 and returns (exception return ends the batch).
fn wfe_timer_irq() -> Rp2040System {
    let mut sys = Rp2040System::new();
    // Thread: wfe; b <wfe>
    load(&[0xBF20, 0xE7FD], 0x2000_0000, &mut sys);
    // Handler: str r1,[r2] (INTR W1C); ldr r0,[r3]; adds r0,#1; str r0,[r3]; bx lr
    load(
        &[0x6011, 0x6818, 0x3001, 0x6018, 0x4770],
        0x2000_0200,
        &mut sys,
    );
    // Vector table at 0x2000_1000: IRQ0 / IRQ1 -> handler.
    for irq in 0..2u32 {
        sys.bus
            .sram_mut()
            .load(0x2000_1040 + irq * 4, &0x2000_0201u32.to_le_bytes());
    }
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.sp_main = 0x2004_0000;
    sys.core0.cpu.r[1] = 0x3;
    sys.core0.cpu.r[2] = 0x4005_4034;
    sys.core0.cpu.r[3] = 0x2001_0000;
    sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
    sys.core0.scs.nvic.write_reg(0xE000_E100, 0x3);
    sys.periph.timer.write(Tick(0), 0x38, 0x3); // INTE
    sys.periph.timer.write(Tick(0), 0x10, 3); // ALARM0 @ 3 us
    sys.periph.timer.write(Tick(0), 0x14, 70); // ALARM1 @ 70 us
    sys
}

#[test]
fn wfe_sleep_woken_by_timer_irq() {
    let mut probe = wfe_timer_irq();
    probe.run_until(Tick(10_000));
    assert_eq!(
        probe.bus.sram().read32(0x2001_0000),
        Some(2),
        "both alarms taken"
    );
    check(wfe_timer_irq, 600);
}

/// Busy CPU-only loop with armed timer alarms that fire without an IRQ
/// (INTE clear): the window must still stop at each alarm deadline.
fn armed_alarm_no_irq() -> Rp2040System {
    let mut sys = parked_loop();
    sys.periph.timer.write(Tick(0), 0x10, 1);
    sys.periph.timer.write(Tick(0), 0x14, 9);
    sys.periph.timer.write(Tick(0), 0x18, 33);
    sys
}

#[test]
fn armed_alarms_without_irq() {
    check(armed_alarm_no_irq, 300);
}

#[test]
fn paced_uart_arrival() {
    let make = || {
        let mut sys = settled(parked_loop());
        for (index, uart) in [&mut sys.periph.uart0, &mut sys.periph.uart1]
            .into_iter()
            .enumerate()
        {
            uart.write(0x30, 0x301); // UARTCR: UARTEN | TXE | RXE
            uart.set_rx_baud_override(Some(1_000_000 + 250_000 * index as u32));
        }
        use mimop::board::UartRxAccept;
        for (index, byte) in [(0, b'X'), (0, b'Y'), (1, b'Z')] {
            assert!(matches!(
                sys.push_uart_rx_paced(index, byte),
                UartRxAccept::Accepted { .. }
            ));
        }
        sys
    };
    check(make, 3000);
}

#[test]
fn uart_tx_burst_irq_matches_single_step() {
    for index in 0..2u32 {
        let make = || {
            let mut sys = parked_loop();
            // Poll TXFF, write forty bytes, then park. The IRQ clears TXIC.
            load(
                &[
                    0x69A0, 0x4228, 0xD1FC, 0x7022, 0x3201, 0x2A28, 0xD1F8, 0xE7FE,
                ],
                0x2000_0000,
                &mut sys,
            );
            load(
                &[0x2020, 0x6470, 0x6838, 0x3001, 0x6038, 0x4770],
                0x2000_0200,
                &mut sys,
            );
            sys.bus
                .sram_mut()
                .load(0x2000_1090 + index * 4, &0x2000_0201u32.to_le_bytes());
            let base = 0x4003_4000 + index * 0x4000;
            sys.core0.cpu.r[4] = base;
            sys.core0.cpu.r[5] = 1 << 5;
            sys.core0.cpu.r[6] = base;
            sys.core0.cpu.r[7] = 0x2001_0000;
            sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
            sys.core0.scs.nvic.write_reg(0xE000_E100, 1 << (20 + index));
            let uart = if index == 0 {
                &mut sys.periph.uart0
            } else {
                &mut sys.periph.uart1
            };
            uart.write(0x024, 1);
            uart.write(0x02c, (3 << 5) | (1 << 4));
            uart.write(0x030, 0x101);
            uart.write(0x038, 1 << 5);
            sys
        };
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(60_000));
        assert_eq!(probe.core0.cpu.r[2], 40);
        assert!(probe.bus.sram().read32(0x2001_0000).unwrap_or(0) > 0);
        let uart = if index == 0 {
            &mut probe.periph.uart0
        } else {
            &mut probe.periph.uart1
        };
        assert_eq!(uart.drain_tx(), (0..40).collect::<Vec<_>>());
    }
}

#[test]
fn uart_tx_completion_is_independent_of_host_drain_cadence() {
    let run = |drain_interval: u64| {
        let mut sys = settled(parked_loop());
        let uart = &mut sys.periph.uart0;
        uart.write(0x024, 1);
        uart.write(0x02c, (3 << 5) | (1 << 4));
        uart.write(0x030, 0x101);
        for byte in b"ABC" {
            uart.write(0, u32::from(*byte));
        }
        sys.step_one();
        let mut completions = Vec::new();
        let mut output = Vec::new();
        while sys.current_tick.0 < 4_000 {
            let now = sys.current_tick.0;
            if let Some(due) = sys.periph.uart0.next_tx_due(now)
                && completions.last().copied() != Some(due)
            {
                completions.push(due);
            }
            sys.run_until(Tick(now + 1));
            if sys.current_tick.0.is_multiple_of(drain_interval) {
                output.extend(sys.periph.uart0.drain_tx());
            }
        }
        output.extend(sys.periph.uart0.drain_tx());
        (completions, output, sys.periph.uart0.read(0x018))
    };
    let frequent = run(8);
    let end_only = run(4_000);
    assert_eq!(frequent, end_only);
    assert_eq!(frequent.0.len(), 3);
    assert_eq!(frequent.1, b"ABC");
}

#[test]
fn dma_psm_proc1_reset_matches_single_step() {
    let make = || {
        let mut sys = settled(parked_loop());
        load(&[0xe7fe], 0x2000_0100, &mut sys);
        sys.periph.psm.write(0, 1 << 15, WriteKind::Normal);
        sys.launch_core1(0x2000_0101, 0x2004_0000, 0x2000_0000);
        sys.bus
            .sram_mut()
            .load(0x2001_0000, &(1u32 << 16).to_le_bytes());
        dma_channel(&mut sys, 0, 0x2001_0000, 0x4001_0004, 1, 2, 0x3f, 0);
        sys
    };
    compare(make(), make(), &[2, 3, 4, 8]);
    let mut sys = make();
    sys.run_until(Tick(2));
    assert!(!sys.core1.is_running());
}

#[test]
fn adc_free_running_and_rtc_seconds() {
    let make = || {
        let mut sys = parked_loop();
        sys.periph.adc.write(Tick(0), 0x00, 0x1 | 0x8); // CS: EN | START_MANY
        sys.periph.rtc.write(Tick(0), 0x00, 299); // CLKDIV_M1: 300 ticks / s
        sys.periph.rtc.write(Tick(0), 0x0C, 0x1); // CTRL: RTC_ENABLE
        sys
    };
    check(make, 700);
}

#[test]
fn pwm_running_slice() {
    let make = || {
        let mut sys = parked_loop();
        sys.periph.pwm.write(0x10, 7); // CH0_TOP
        sys.periph.pwm.write(0x00, 1); // CH0_CSR: EN
        sys
    };
    check(make, 300);
}

#[test]
fn pwm_routed_edges_batch_and_match_each_tick() {
    for phase_correct in [false, true] {
        for inverted_a in [false, true] {
            let make = || {
                let mut sys = parked_loop();
                sys.periph.io_bank0.write(0x4001_4004, 4);
                sys.periph.io_bank0.write(0x4001_400c, 4);
                sys.periph.pwm.write(0x04, 2 << 4);
                sys.periph.pwm.write(0x0c, 3 | (5 << 16));
                sys.periph.pwm.write(0x10, 7);
                sys.periph.pwm.write(
                    0,
                    1 | ((phase_correct as u32) << 1) | ((inverted_a as u32) << 2),
                );
                sys
            };
            compare_every_tick(make, 100);
            let mut probe = make();
            probe.run_until(Tick(2000));
            assert!(
                probe.batched_ticks() > 500,
                "PWM edges should leave quiet ticks batched"
            );
            assert!(!probe.periph.pwm.is_lazy());
            compare(make(), make(), &[2000]);
        }
    }
}

#[test]
fn pwm_pio_overlapping_resolves_match_each_tick() {
    for routed in [false, true] {
        let make = || {
            let mut sys = pio_with_code(&[0xe7fe]);
            pio_program(&mut sys, 0, &[0xe301, 0xe300], 3);
            if routed {
                sys.periph.io_bank0.write(0x4001_4014, 4);
            }
            sys.periph.pwm.write(0x04, 4 << 4);
            sys.periph.pwm.write(0x10, 0xffff);
            sys.periph.pwm.write(0, 1);
            sys.step_one();
            sys
        };
        compare_every_tick(make, 100);
        let mut probe = make();
        probe.run_until(Tick(1000));
        assert!(probe.fused_ticks() > 500, "routed {routed}");
    }
}

#[test]
fn pwm_unrouted_long_window_batches() {
    let make = || {
        let mut sys = parked_loop();
        sys.periph.pwm.write(0x04, 4 << 4);
        sys.periph.pwm.write(0x10, 0xffff);
        sys.periph.pwm.write(0, 1);
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(100_000));
    assert!(probe.batched_ticks() >= 99_000);
    assert!(!probe.periph.pwm.is_lazy());
    compare(make(), make(), &[100_000]);
}

#[test]
fn pwm_cpu_register_access_flushes_quiet_ticks() {
    // Accesses happen after forty quiet instructions, before this tick's tail.
    for (offset, instruction, value) in [
        (0x08, 0x6801, 0),    // CTR read
        (0xa4, 0x6801, 0),    // INTR read
        (0x0c, 0x6001, 9),    // CC write
        (0x200c, 0x6001, 8),  // CC SET alias
        (0x10, 0x8001, 11),   // TOP halfword write
        (0x04, 0x7001, 0x20), // DIV byte write
        (0x08, 0x6001, 5),    // CTR write
        (0x00, 0x6001, 0x81), // PH_ADV
        (0x00, 0x6001, 0x41), // PH_RET
        (0xa0, 0x6001, 0),    // global EN
    ] {
        let make = || {
            let mut sys = parked_loop();
            sys.periph.pwm.write(0x04, 4 << 4);
            sys.periph.pwm.write(0x10, 0xffff);
            sys.periph.pwm.write(0, 1);
            let mut code = vec![0xbf00; 40];
            code.extend([0x2100 | value as u16, instruction, 0xe7fe]);
            load(&code, 0x2000_0000, &mut sys);
            sys.core0.cpu.r[0] = 0x4005_0000 + offset;
            sys
        };
        compare_every_tick(make, 64);
        let mut probe = make();
        probe.run_until(Tick(100));
        assert!(probe.batched_ticks() > 30, "offset {offset:#x}");
        assert!(!probe.periph.pwm.is_lazy());
    }
}

#[test]
fn pwm_b_pin_divmode_refuses_batch() {
    let make = || {
        let mut sys = parked_loop();
        sys.periph.pwm.write(0x10, 7);
        sys.periph.pwm.write(0, 1 | (1 << 4));
        sys
    };
    compare_every_tick(make, 64);
    let mut probe = make();
    probe.run_until(Tick(100));
    assert_eq!(probe.batched_ticks(), 0);
}

#[test]
fn pwm_dma_cc_write_escapes_and_matches() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.periph.pwm.write(0x04, 4 << 4);
        sys.periph.pwm.write(0x10, 0xffff);
        sys.periph.pwm.write(0, 1);
        sys.bus.sram_mut().write32(0x2001_0000, 7);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x4005_000c, 1, 2, 0x3f, 0);
        sys
    };
    compare_every_tick(make, 10);
    let mut probe = make();
    probe.run_until(Tick(20));
    assert!(probe.batch_exits() > 0);
    assert!(!probe.periph.pwm.is_lazy());
}

#[test]
fn pio_waits_on_pwm_pad_while_cpu_batches() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 4);
        sys.periph.pwm.write(0x04, 2 << 4);
        sys.periph.pwm.write(0x0c, 3);
        sys.periph.pwm.write(0x10, 7);
        sys.periph.pwm.write(0, 1);
        pio_program(&mut sys, 0, &[0x20a0, 0x2020], 1);
        sys.step_one();
        sys
    };
    compare_every_tick(make, 100);
    let mut probe = make();
    probe.run_until(Tick(1000));
    assert!(probe.batched_ticks() > 500);
    assert!(!probe.periph.pwm.is_lazy());
}

#[test]
fn pwm_wrap_deadline_enters_hand_assembled_handler() {
    let make = || {
        let mut sys = settled(parked_loop());
        let vtor = 0x2000_1000;
        let handler = 0x2000_0200;
        sys.bus
            .sram_mut()
            .load(vtor + 4 * (16 + 4), &(handler | 1u32).to_le_bytes());
        load(
            &[
                0x4803, 0x2105, 0x6001, 0x4803, 0x2101, 0x6001, 0x4770, 0xbf00,
            ],
            handler,
            &mut sys,
        );
        sys.bus
            .sram_mut()
            .load(handler + 16, &0x4005_000cu32.to_le_bytes());
        // The handler acknowledges INTR so later wraps end later windows too.
        sys.bus
            .sram_mut()
            .load(handler + 20, &0x4005_00a4u32.to_le_bytes());
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys.core0.scs.nvic.write_reg(0xE000_ED08, vtor);
        sys.core0.scs.nvic.write_reg(0xE000_E100, 1 << 4);
        sys.write_io_bank0(0x4001_4004, 4);
        sys.periph.pwm.write(4, 0x20);
        sys.periph.pwm.write(0x0c, 1);
        sys.periph.pwm.write(0x10, 7);
        sys.periph.pwm.write(0xa8, 1);
        sys.periph.pwm.write(0, 1);
        sys
    };
    let mut reference = make();
    for target in [14, 15, 16, 17, 24, 40, 80, 81, 200, 600] {
        while reference.current_tick.0 < target {
            reference.step_one();
        }
        let mut candidate = make();
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("PWM deadline {target}"));
        assert!(candidate.batched_ticks() > 0);
        if target == 80 {
            assert_eq!(candidate.periph.pwm.read(0x0c), 5);
        }
        if target == 600 {
            assert!(
                candidate.batched_ticks() > 200,
                "batched {}",
                candidate.batched_ticks()
            );
        }
    }
}

#[test]
fn pwm_wrap_handler_rewrites_cc_across_windows() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "pwm_fade") else {
        return;
    };
    let make = || {
        let mut sys = Rp2040System::new();
        sys.load_elf(&elf).unwrap();
        for _ in 0..1000 {
            sys.step_one();
        }
        assert!(sys.periph.pwm.slice_enabled(4));
        sys.periph.pwm.write(4 * 0x14 + 0x10, 31);
        // Let the old period wrap and latch the buffered TOP.
        sys.periph.pwm.write(4 * 0x14 + 0x08, 0xfffe);
        sys
    };
    let mut reference = make();
    let start = reference.current_tick.0;
    for delta in [5, 17, 100, 333, 1000, 5000] {
        let target = start + delta;
        while reference.current_tick.0 < target {
            reference.step_one();
        }
        let mut candidate = make();
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("PWM IRQ tick {target}"));
        if delta == 5000 {
            assert!(candidate.batched_ticks() > 0);
            assert_ne!(candidate.periph.pwm.read(4 * 0x14 + 0x0c), 0);
        }
    }
}

/// IRQ state poked from the host between `run_until` calls must be
/// settled on the very next tick, exactly as `step_one` would:
/// - an asserted peripheral line (timer INTF force, NVIC line disabled)
///   with nothing pending yet: the settle pends it every tick;
/// - an enabled line whose handler then runs (exception entry / return);
/// - an NVIC pending bit set directly, with no peripheral line.
#[test]
fn externally_raised_irq_state() {
    let forced = || {
        let mut sys = settled(parked_loop());
        sys.periph.timer.write(sys.current_tick, 0x38, 0x1); // INTE alarm0
        sys.periph.timer.write(sys.current_tick, 0x3C, 0x1); // INTF alarm0
        sys
    };
    check(forced, 200);
    let enabled = || {
        let mut sys = settled(wfe_timer_irq());
        sys.periph.timer.write(sys.current_tick, 0x3C, 0x4); // INTF alarm2 (handler can't ack)
        sys.core0.scs.nvic.write_reg(0xE000_E100, 0x7);
        sys.bus
            .sram_mut()
            .load(0x2000_1048, &0x2000_0201u32.to_le_bytes());
        sys
    };
    check(enabled, 200);
    let nvic_pending = || {
        let mut sys = settled(wfe_timer_irq());
        sys.core0.scs.nvic.write_reg(0xE000_E100, 1 << 5);
        sys.bus
            .sram_mut()
            .load(0x2000_1054, &0x2000_0201u32.to_le_bytes());
        sys.core0.scs.nvic.set_pending(5);
        sys
    };
    let mut probe = nvic_pending();
    probe.run_until(Tick(50));
    assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(1));
    check(nvic_pending, 200);
}

#[test]
fn dual_core_parked() {
    let make = || {
        let mut sys = parked_loop();
        sys.launch_core1(0x2000_0001, 0x2003_0000, 0x2000_1000);
        sys
    };
    check(make, 200);
}

/// The SIO FIFO write that delivers the final boot word launches core 1
/// in the middle of a would-be batch; core 1 must run on that same tick.
fn last_boot_word() -> Rp2040System {
    let mut sys = Rp2040System::new();
    // core1 entry: b .
    load(&[0xE7FE], 0x2000_3000, &mut sys);
    // core0: 12 x nop; str r1,[r0] (FIFO_WR); b .
    // (tick 0 takes step_one for the initial gpio_dirty; the store lands
    // inside the batch that follows.)
    let mut code = vec![0xBF00u16; 12];
    code.extend([0x6001, 0xE7FE]);
    load(&code, 0x2000_0000, &mut sys);
    for word in [0, 0, 1, 0x2000_2000, 0x2003_8000] {
        sys.write_sio_core(0, 0x054, word);
        // Drain the ROM echo so core0's RX FIFO doesn't fill.
        let _ = sys.periph.sio.read(0, 0x058);
    }
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.sp_main = 0x2004_0000;
    sys.core0.cpu.r[0] = 0xD000_0054;
    sys.core0.cpu.r[1] = 0x2000_3001;
    sys
}

#[test]
fn final_fifo_word_launches_core1_during_a_batch() {
    let mut probe = last_boot_word();
    probe.run_until(Tick(12));
    assert!(!probe.core1.is_running());
    probe.run_until(Tick(14));
    assert!(probe.core1.is_running());
    check(last_boot_word, 64);
}

/// A CPU fault mid-batch must settle the faulting tick like step_one.
#[test]
fn fault_inside_batch() {
    let make = || {
        let mut sys = Rp2040System::new();
        // 40 x nop, then udf #0
        let mut code = vec![0xBF00u16; 40];
        code.push(0xDE00);
        load(&code, 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys
    };
    check(make, 64);
}

/// The batch path must actually run on CPU-only firmware: an equivalence
/// suite alone would also pass if every window were refused.
#[test]
fn batch_path_is_taken() {
    let mut sys = parked_loop();
    sys.run_until(Tick(100_000));
    assert!(
        sys.batched_ticks() >= 99_000,
        "parked loop batched only {} of 100000 ticks",
        sys.batched_ticks()
    );
    if let Some(elf) =
        mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "blink_simple")
    {
        let mut sys = elf_system(&elf);
        sys.run_until(Tick(100_000));
        assert!(
            sys.batched_ticks() >= 90_000,
            "blink_simple batched only {} of 100000 ticks",
            sys.batched_ticks()
        );
    }
    // step_one never counts.
    let mut sys = parked_loop();
    for _ in 0..1000 {
        sys.step_one();
    }
    assert_eq!(sys.batched_ticks(), 0);
}

/// Exercise transitions out of the fused loop after it has executed several
/// instructions, then compare every observable tick with `step_one`.
#[test]
fn fused_core0_transitions_match_step_one() {
    let program = |body: &[u16], r0: u32, r1: u32| {
        let mut sys = Rp2040System::new();
        let mut code = vec![0xBF00; 8]; // first tick settles initial GPIO state
        code.extend_from_slice(body);
        load(&code, 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys.core0.cpu.r[0] = r0;
        sys.core0.cpu.r[1] = r1;
        sys
    };

    // Sequential fetches miss the decode cache while the loop is active.
    let miss = || program(&[0xBF00, 0xBF00, 0xE7FE], 0, 0);
    compare_every_tick(miss, 20);
    let mut probe = miss();
    probe.run_until(Tick(30));
    assert!(probe.fused_ticks() > 0);

    // Execute the target once, overwrite it with `adds r2,#1`, then branch
    // back. The next fetch must see the new instruction, not its cached NOP.
    let smc = || program(&[0xBF00, 0x6008, 0xE7FC], 0x3201, 0x2000_0010);
    compare_every_tick(smc, 24);
    let mut probe = smc();
    probe.run_until(Tick(24));
    assert!(probe.fused_ticks() > 0);
    assert!(probe.code_cache_flushes() >= 2);
    assert!(probe.core0.cpu.r[2] > 0, "rewritten instruction executed");

    let mmio = || program(&[0x6008, 0xE7FE], 1, 0xD000_0014); // SIO GPIO_OUT_SET
    compare_every_tick(mmio, 20);
    let mut probe = mmio();
    probe.run_until(Tick(20));
    assert!(probe.fused_ticks() > 0);
    let fault = || program(&[0x6808, 0xE7FE], 0, 0x7000_0000);
    compare_every_tick(fault, 12);
    let mut probe = fault();
    probe.run_until(Tick(12));
    assert!(probe.fused_ticks() > 0);
    assert!(probe.is_halted());

    let sleep = || program(&[0xBF20, 0xE7FE], 0, 0); // WFE, no event
    compare_every_tick(sleep, 20);
    let event = || program(&[0xBF40, 0xBF20, 0xE7FE], 0, 0); // SEV, WFE consumes event
    compare_every_tick(event, 20);

    compare_every_tick(armed_alarm_no_irq, 40);
    // ALARM0 fires at 3 us (375 ticks); the handler's BX LR is EXC_RETURN.
    compare_every_tick(wfe_timer_irq, 400);
    let mut probe = wfe_timer_irq();
    probe.run_until(Tick(400));
    assert_eq!(
        probe.bus.sram().read32(0x2001_0000),
        Some(1),
        "handler returned"
    );
}

#[test]
fn fused_firmware_path_is_taken() {
    for name in ["blink_toggle", "arith_loop"] {
        let elf = if name == "arith_loop" {
            mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name)
        } else {
            mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name)
        };
        let Some(elf) = elf else {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{name}: toolchain unavailable"
            ));
            continue;
        };
        let mut sys = elf_system(&elf);
        sys.run_until(Tick(10_000));
        assert!(sys.fused_ticks() > 0, "{name} did not use fused loop");
        compare_every_tick(|| elf_system(&elf), 100);
        if name == "arith_loop" {
            compare(
                elf_system(&elf),
                elf_system(&elf),
                &(5_000..=5_300).collect::<Vec<_>>(),
            );
        }
    }
}

/// The initial NOPs get past the first GPIO settle before the interesting
/// sequence. Each case must execute through the fused loop.
#[test]
fn fused_middle_transitions_match_step_one() {
    let program = |body: &[u16], r0: u32, r1: u32| {
        let mut sys = Rp2040System::new();
        let mut code = vec![0xBF00; 8];
        code.extend_from_slice(body);
        load(&code, 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys.core0.cpu.r[0] = r0;
        sys.core0.cpu.r[1] = r1;
        sys
    };
    let cases: &[(&[u16], u32, u32, u64)] = &[
        // Store changes a later instruction to ADDS r2,#1.
        (&[0x6008, 0xBF00, 0xBF00, 0xE7FE], 0x3201, 0x2000_0014, 24),
        // Store changes an already cached decode on a later trip around the loop.
        (&[0xBF00, 0x6008, 0xE7FC], 0x3201, 0x2000_0010, 24),
        // SIO MMIO store and load in the middle of straight-line code.
        (&[0xBF00, 0x6008, 0xBF00, 0xE7FE], 1, 0xD000_0014, 24),
        (&[0xBF00, 0x6808, 0xBF00, 0xE7FE], 0, 0xD000_0000, 24),
        // Unmapped load faults after the fused loop has started.
        (&[0xBF00, 0x6808, 0xBF00], 0, 0x7000_0000, 16),
        // Excluded first instruction and an instruction immediately before one.
        (&[0xBF40, 0xBF00, 0xE7FE], 0, 0, 20),
        (&[0xBF00, 0xBF40, 0xE7FE], 0, 0, 20),
        (&[0xBF00, 0xB672, 0xE7FE], 0, 0, 20),
        // An undefined first instruction faults through the per-tick path.
        (&[0xDE00, 0xE7FE], 0, 0, 20),
        // BL is 32-bit; return through BX LR.
        (&[0xBF00, 0xF000, 0xF800, 0xE7FE], 0, 0, 20),
        // A quiet ADDS immediately precedes a full SIO store that breaks.
        (&[0x3001, 0x6008, 0xE7FE], 0, 0xD000_0014, 20),
    ];
    for &(body, r0, r1, ticks) in cases {
        let make = || program(body, r0, r1);
        compare_every_tick(make, ticks);
        let mut probe = make();
        probe.run_until(Tick(ticks));
        assert!(probe.fused_ticks() >= 8, "body {body:?}");
    }
}

#[test]
fn fused_window_ends_mid_sequence_at_alarm() {
    let make = || {
        let mut sys = parked_loop();
        let mut code = vec![0xBF00; 300];
        code.push(0xE7FE);
        load(&code, 0x2000_0000, &mut sys);
        sys.periph.timer.write(Tick(0), 0x10, 3); // 375 ticks; conservative batch barrier at 251
        sys
    };
    compare_every_tick(make, 265);
    let mut probe = make();
    probe.run_until(Tick(265));
    assert!(probe.fused_ticks() > 200);
}

#[test]
fn fused_exception_returns_match_step_one() {
    let bx = || wfe_timer_irq();
    compare_every_tick(bx, 400);
    let pop = || {
        let mut sys = wfe_timer_irq();
        // Save EXC_RETURN on entry, then restore it through POP {pc}.
        load(
            &[0xB500, 0x6011, 0x6818, 0x3001, 0x6018, 0xBD00],
            0x2000_0200,
            &mut sys,
        );
        sys
    };
    compare_every_tick(pop, 400);
    for make in [bx as fn() -> Rp2040System, pop as fn() -> Rp2040System] {
        let mut probe = make();
        probe.run_until(Tick(375));
        let before_irq = probe.fused_ticks();
        probe.run_until(Tick(400));
        assert!(probe.fused_ticks() > before_irq, "handler used fused loop");
        assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(1));
    }
}

#[test]
fn fused_decode_cache_eviction_matches_step_one() {
    // B +0 advances four bytes, using every second cache slot.
    const LAP: usize = mimop_cortex_m::v6m::decode_cache::ENTRIES / 2;
    const END: u64 = LAP as u64 + 200;
    let make = || {
        let mut sys = parked_loop();
        let mut code = Vec::with_capacity((LAP + 100) * 2 + 1);
        for _ in 0..(LAP + 100) {
            code.extend([0xE000, 0xBF00]);
        }
        code.push(0xE7FE);
        load(&code, 0x2000_0000, &mut sys);
        sys
    };
    compare(make(), make(), &[1, 256, 1_024, LAP as u64, END]);
    let mut probe = make();
    probe.run_until(Tick(END));
    assert!(probe.fused_ticks() > LAP as u64);
}

/// A PIO SM with CLKDIV > 1 is due only every `period` ticks, so windows
/// open between its steps and must end exactly at each due tick.
#[test]
fn clock_divided_pio_sm() {
    let make = || {
        let mut sys = settled(parked_loop());
        let now = sys.current_tick;
        let pio = &mut sys.periph.pio0;
        let w = |pio: &mut mimop_rp2040::pio::block::PioBlock, off: u32, v: u32| {
            pio.write_reg(off, v, WriteKind::Normal, now)
        };
        w(pio, 0x048, 0xE001); // set pins, 1
        w(pio, 0x04C, 0xE000); // set pins, 0
        w(pio, 0x0C8, 37 << 16); // SM0_CLKDIV: INT = 37
        w(pio, 0x0CC, 1 << 12); // SM0_EXECCTRL: WRAP_TOP = 1, WRAP_BOTTOM = 0
        w(pio, 0x0DC, 1 << 26); // SM0_PINCTRL: SET_COUNT = 1, SET_BASE = 0
        w(pio, 0x000, 0x1); // CTRL: SM0_EN
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(2_000));
    assert!(probe.batched_ticks() > 0, "windows open between PIO steps");
    assert!(
        probe.periph.pio0.sm_snapshot(0).pc <= 1
            && probe.periph.pio0.next_due().unwrap().0 >= 2_000,
        "SM keeps running"
    );
    check(make, 400);
}

fn check_spi_rx_window(make: impl Fn() -> Rp2040System) {
    // RP2040 §4.4.3.6.1, §§4.4.3.8–13. Four 8-bit frames at
    // clk_sys / 2, with a one-bit FSS gap between frames (SPH=0).
    const RX_TICK: u64 = (4 * 8 + 3) * 2;
    let mut probe = make();
    probe.run_until(Tick(RX_TICK));
    assert!(!probe.periph.spi0.has_pending_interrupt());
    assert_eq!(probe.periph.spi0.due(), RX_TICK);
    // run_until excludes its limit. The next tick settles RXIM.
    probe.run_until(Tick(RX_TICK + 1));
    assert!(probe.periph.spi0.has_pending_interrupt());
    check(make, RX_TICK + 2);
}

/// Sub-word MMIO writes (the native path: UART DR, SSPDR, IC_DATA_CMD,
/// PIO TXF) must end a batch like 32-bit ones. Loopback SPI0 with RXIM:
/// the fourth received word raises the interrupt at frame completion.
#[test]
fn subword_mmio_write_ends_batch() {
    let make = || {
        let mut sys = Rp2040System::new();
        // 4 x (strb r1,[r0]; 6 x nop); b .
        let mut code = Vec::new();
        for _ in 0..4 {
            code.push(0x7001);
            code.extend([0xBF00u16; 6]);
        }
        code.push(0xE7FE);
        load(&code, 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2004_0000;
        sys.core0.cpu.r[0] = 0x4003_C008; // SPI0 SSPDR
        sys.core0.cpu.r[1] = 0x55;
        sys.periph.clocks.write(0x48, 1 << 11, WriteKind::Normal); // clk_peri = clk_sys
        sys.periph.spi0.write(0x10, 2); // CPSR
        sys.periph.spi0.write(0x00, 7); // CR0: 8-bit
        sys.periph.spi0.write(0x14, 0x4); // IMSC: RXIM
        sys.periph.spi0.write(0x04, 0x3); // CR1: LBM | SSE
        settled(sys)
    };
    check_spi_rx_window(make);
}

/// A host debug halt of core 0 between `run_until` calls: the batch must
/// not step a debug-halted core.
#[test]
fn debug_halted_core0() {
    let make = || {
        let mut sys = Rp2040System::new();
        load(&[0x3001, 0xE7FD], 0x2000_0000, &mut sys); // adds r0,#1; b .-2
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.sp_main = 0x2004_0000;
        let mut sys = settled(sys);
        sys.halt(0);
        sys
    };
    check(make, 100);
}

/// GPIO state poked from the host between `run_until` calls marks a
/// re-resolve, which the next tick must settle as `step_one` does.
#[test]
fn host_gpio_poke() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 5); // GPIO0_CTRL: FUNCSEL = SIO
        sys.write_sio(0x020, 1); // GPIO_OE
        sys.write_sio(0x010, 1); // GPIO_OUT
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(10));
    assert_eq!(probe.pin_levels() & 1, 1, "GPIO0 driven high");
    check(make, 100);
}

/// One host-forced IRQ line per settle source the window checks (timer is
/// covered by `externally_raised_irq_state`): with nothing pending yet,
/// the settle pends the line every tick, so no window may open.
#[test]
fn forced_irq_line_per_settle_source() {
    type Force = fn(&mut Rp2040System);
    let cases: [(&str, Force); 9] = [
        ("dma", |s| {
            s.dma.write_reg(0x404, 1, WriteKind::Normal); // INTE0
            s.dma.write_reg(0x408, 1, WriteKind::Normal); // INTF0
        }),
        ("pio0", |s| {
            let now = s.current_tick;
            s.periph
                .pio0
                .write_reg(0x12C, 0x100, WriteKind::Normal, now);
            s.periph
                .pio0
                .write_reg(0x130, 0x100, WriteKind::Normal, now);
        }),
        ("pio1", |s| {
            let now = s.current_tick;
            s.periph
                .pio1
                .write_reg(0x12C, 0x100, WriteKind::Normal, now);
            s.periph
                .pio1
                .write_reg(0x130, 0x100, WriteKind::Normal, now);
        }),
        ("spi0", |s| {
            s.periph.spi0.write(0x14, 0x8); // IMSC: TXIM (TX FIFO empty)
        }),
        ("spi1", |s| {
            s.periph.spi1.write(0x14, 0x8);
        }),
        ("i2c0", |s| {
            s.periph.i2c0.write(0x30, 0x10); // IC_INTR_MASK: TX_EMPTY
            s.periph.i2c0.write(0x6C, 0x1); // IC_ENABLE
        }),
        ("adc", |s| {
            let now = s.current_tick;
            s.periph.adc.write(now, 0x18, 1); // INTE
            s.periph.adc.write(now, 0x1C, 1); // INTF
        }),
        ("pwm", |s| {
            s.periph.pwm.write(0xA8, 1); // INTE
            s.periph.pwm.write(0xAC, 1); // INTF
        }),
        ("rtc", |s| {
            let now = s.current_tick;
            s.periph.rtc.write(now, 0x24, 1); // INTE
            s.periph.rtc.write(now, 0x28, 1); // INTF
        }),
    ];
    for (name, force) in cases {
        eprintln!("{name}");
        let make = || {
            let mut sys = settled(parked_loop());
            force(&mut sys);
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(300));
        assert_ne!(probe.core0.scs.nvic.pending(), 0, "{name}: line pended");
        assert_eq!(probe.batched_ticks(), 0, "{name}: no window opens");
        check(make, 100);
    }
}

// ---------------------------------------------------------------------------
// Dual core (lockstep batching: CPU0 then CPU1 every tick, tail skipped)
// ---------------------------------------------------------------------------

const CORE1_CODE: u32 = 0x2000_0400;

/// Core 0 runs `core0` at 0x2000_0000, core 1 runs `core1` at
/// [`CORE1_CODE`] (launched directly, sharing the vector table at
/// 0x2000_1000); `setup` then adjusts registers or peripherals.
fn dual(core0: &[u16], core1: &[u16], setup: impl Fn(&mut Rp2040System)) -> Rp2040System {
    let mut sys = Rp2040System::new();
    // Direct host launch bypasses the SDK's FIFO drain of the ROM ready zero.
    sys.periph.sio.fifo.drain_rx(0);
    load(core0, 0x2000_0000, &mut sys);
    load(core1, CORE1_CODE, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.sp_main = 0x2004_0000;
    sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
    sys.launch_core1(CORE1_CODE | 1, 0x2003_0000, 0x2000_1000);
    sys.core0.clear_event();
    sys.core1.clear_event();
    setup(&mut sys);
    sys
}

#[test]
fn dual_one_awake_store_and_sev() {
    let sleeper = [0xbf20, 0x3501, 0xe7fe];
    let mut worker = vec![0x3301; 48];
    worker.extend([0x6013, 0xbf40, 0xe7fe]);
    for awake in [1, 0] {
        let make = || {
            let (a, b) = if awake == 0 {
                (&worker[..], &sleeper[..])
            } else {
                (&sleeper[..], &worker[..])
            };
            dual(a, b, |s| {
                s.core0.cpu.r[2] = 0x2001_0000;
                s.core1.cpu.r[2] = 0x2001_0000;
            })
        };
        compare_every_tick(make, 52);
        let mut probe = make();
        probe.run_until(Tick(49));
        if awake == 1 {
            assert!(probe.core0.is_wfe_sleeping());
            assert!(probe.fused_dual_ticks() > 40);
        } else {
            assert!(probe.core1.is_wfe_sleeping());
        }
        assert_eq!(probe.bus.sram().read32(0x2001_0000), Some(48));
        // WFE re-executes to consume the event. Only CPU1 still has
        // a slot on the tick when its peer issues SEV.
        probe.run_until(Tick(50));
        assert_eq!(probe.event_register(1 - awake), awake == 1);
        probe.run_until(Tick(51));
        assert!(!probe.event_register(1 - awake));
        assert_eq!(probe.core1.cpu.r[5], u32::from(awake == 0));
        probe.run_until(Tick(52));
        assert_eq!(probe.core0.cpu.r[5], u32::from(awake == 1));
    }
}

#[test]
fn dual_one_awake_core1_mmio_exit() {
    // SIO CPUID exposes a stale core-0 bus binding. The MMIO exit must
    // finish the tick without giving either CPU another instruction.
    let mut code = vec![0x3301; 16];
    code.extend([0x6810, 0x3301, 0xe7fe]);
    let make = || {
        dual(&[0xbf30, 0xe7fe], &code, |s| {
            s.core1.cpu.r[2] = 0xd000_0000;
        })
    };
    compare_every_tick(make, 20);
    let mut probe = make();
    probe.run_until(Tick(20));
    assert!(probe.fused_dual_ticks() > 10);
    assert!(probe.is_sleeping(0));
    assert_eq!(probe.core1.cpu.r[0], 1);
}

/// `str r3,[r2]; adds r3,#1; b <str>`
const STORE_LOOP: [u16; 3] = [0x6013, 0x3301, 0xE7FC];

/// Both cores parked on `b .` and dualcore_idle (FIFO boot, then both
/// spin) must actually take the batch path.
#[test]
fn dual_core_batch_path_is_taken() {
    let mut sys = dual(&[0xE7FE], &[0xE7FE], |_| {});
    sys.run_until(Tick(100_000));
    assert!(
        sys.fused_dual_ticks() >= 99_000,
        "dual parked loop batched only {} of 100000 ticks",
        sys.fused_dual_ticks()
    );
    if let Some(elf) =
        mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "dualcore_idle")
    {
        let mut sys = elf_system(&elf);
        sys.run_until(Tick(100_000));
        assert!(sys.core1.is_running());
        assert!(
            sys.fused_dual_ticks() >= 90_000,
            "dualcore_idle batched only {} of 100000 ticks",
            sys.fused_dual_ticks()
        );
    }
}

/// Both cores run the same 3-instruction store loop: to the same SRAM word
/// and to adjacent words in different banks (no contention). In the
/// same-bank case core 1 loses only on tick 0 (taken by `step_one`, since a
/// fresh system is `gpio_dirty`); that stall offsets the two loops so they
/// never store on the same tick again. Contention inside a batch is covered
/// by `core1_rolled_back_inside_batch`. Bank ownership must be reset per
/// tick, or core 1 would stall on core 0's stale ownership.
#[test]
fn dual_core_sram_writes_same_and_different_bank() {
    for (name, core1_addr) in [("same bank", 0x2001_0000u32), ("other bank", 0x2001_0004)] {
        eprintln!("{name}");
        let make = || {
            dual(&STORE_LOOP, &STORE_LOOP, |s| {
                s.core0.cpu.r[2] = 0x2001_0000;
                s.core1.cpu.r[2] = core1_addr;
            })
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        assert!(probe.fused_dual_ticks() >= 2_500, "{name}: batched");
        if core1_addr == 0x2001_0000 {
            assert!(probe.bus.contention_count() > 0, "{name}: contended");
        } else {
            assert_eq!(probe.bus.contention_count(), 0, "{name}: no contention");
            assert!(probe.bus.sram().read32(0x2001_0004).unwrap() > 900);
        }
        check(make, 300);
    }
}

/// Core 0 stores to one word on every tick for 200 ticks, then parks;
/// core 1 runs [`STORE_LOOP`] on the same word. Each time core 1 reaches
/// its `str` while core 0 is still storing it loses the bank, is rolled
/// back and retries the next tick, so the contention happens on batched
/// ticks (not only on the `step_one` tick 0).
#[test]
fn core1_rolled_back_inside_batch() {
    let core0: Vec<u16> = [0x6013u16; 200].into_iter().chain([0xE7FE]).collect();
    let make = || {
        dual(&core0, &STORE_LOOP, |s| {
            s.core0.cpu.r[2] = 0x2001_0000;
            s.core1.cpu.r[2] = 0x2001_0000;
        })
    };
    let mut probe = make();
    probe.run_until(Tick(3_000));
    assert!(probe.fused_dual_ticks() >= 2_500, "batched");
    assert!(
        probe.bus.contention_count() > 100,
        "core 1 contended on batched ticks: {}",
        probe.bus.contention_count()
    );
    // After core 0 parks, core 1's loop runs uncontended.
    assert!(probe.bus.sram().read32(0x2001_0000).unwrap() > 500);
    check(make, 50);
}

/// SIO FIFO between two running cores: the pusher writes FIFO_WR and SEVs
/// every 13 ticks; the popper sleeps in WFE, wakes on the FIFO event / SEV,
/// drains FIFO_RD while FIFO_ST.VLD is set (storing the last word at
/// 0x2001_0000 and counting pops in r6), then sleeps again. Each push and
/// pop is MMIO, so the batch ends there and resumes in between. Both
/// directions.
#[test]
fn fifo_push_wakes_wfe_and_drains() {
    // adds r1,#1; str r1,[r0,#0x54] (FIFO_WR); sev; nop x10; b <adds>
    let pusher: Vec<u16> = [0x3101u16, 0x6541, 0xBF40]
        .into_iter()
        .chain([0xBF00; 10])
        .chain([0xE7F1])
        .collect();
    // 0: wfe
    // 1: ldr r2,[r0,#0x50] (FIFO_ST); lsrs r2,r2,#1; bcc <wfe> (VLD clear)
    // 4: ldr r3,[r0,#0x58] (FIFO_RD); str r3,[r5]; adds r6,#1; b <ldr FIFO_ST>
    let popper = [
        0xBF20u16, 0x6D02, 0x0852, 0xD3FB, 0x6D83, 0x602B, 0x3601, 0xE7F8,
    ];
    for core0_pushes in [true, false] {
        eprintln!("core0 pushes: {core0_pushes}");
        let make = || {
            let (c0, c1) = if core0_pushes {
                (&pusher[..], &popper[..])
            } else {
                (&popper[..], &pusher[..])
            };
            dual(c0, c1, |s| {
                for cpu in [&mut s.core0.cpu, &mut s.core1.cpu] {
                    cpu.r[0] = 0xD000_0000;
                    cpu.r[5] = 0x2001_0000;
                }
            })
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        let popper_core = if core0_pushes {
            &probe.core1
        } else {
            &probe.core0
        };
        let pops = popper_core.cpu.r[6];
        assert!(pops > 200, "popper drained {pops} words");
        assert_eq!(
            probe.bus.sram().read32(0x2001_0000),
            Some(pops),
            "every pushed word popped in order"
        );
        assert!(
            probe.fused_dual_ticks() >= 1_500,
            "batched between FIFO accesses"
        );
        check(make, 100);
    }
}

/// SEV from one core wakes the other's WFE: core 0's SEV lets core 1 run on
/// the same tick, core 1's SEV lets core 0 run on the next tick.
#[test]
fn sev_wakes_the_other_core_inside_a_batch() {
    // nop x5; sev; b <first nop>
    let sender: Vec<u16> = [0xBF00u16; 5].into_iter().chain([0xBF40, 0xE7F8]).collect();
    // wfe; adds r4,#1; b <wfe>
    let waiter = [0xBF20u16, 0x3401, 0xE7FC];
    for core0_sends in [true, false] {
        eprintln!("core0 sends: {core0_sends}");
        let make = || {
            if core0_sends {
                dual(&sender, &waiter, |_| {})
            } else {
                dual(&waiter, &sender, |_| {})
            }
        };
        let mut probe = make();
        probe.run_until(Tick(3_000));
        let woken = if core0_sends {
            &probe.core1
        } else {
            &probe.core0
        };
        assert!(woken.cpu.r[4] > 300, "waiter woken repeatedly");
        assert!(
            probe.fused_ticks() + probe.fused_dual_ticks() >= 2_500,
            "batched"
        );
        check(make, 300);
    }
}

/// Both cores sleep in WFE. Timer alarms wake core 0 through its IRQ (core
/// 1 has the line pending but disabled, which must not refuse windows);
/// the handler acknowledges, counts at 0x2001_0000 and SEVs core 1, which
/// counts at 0x2001_0004 and sleeps again. With `both_irq`, core 1 also
/// enables the IRQs and takes them (its stacking contends with core 0's
/// on the same tick, so its exception entry is deferred), counting at
/// 0x2001_0008.
fn dual_sleep(both_irq: bool) -> Rp2040System {
    // core1: wfe; ldr r0,[r5]; adds r0,#1; str r0,[r5]; b <wfe>
    let core1 = [0xBF20u16, 0x6828, 0x3001, 0x6028, 0xE7FA];
    let mut sys = dual(&[0xBF20, 0xE7FD], &core1, |s| {
        s.core1.cpu.r[5] = 0x2001_0004;
        if both_irq {
            s.core1.cpu.r[1] = 0x3;
            s.core1.cpu.r[2] = 0x4005_4034;
            s.core1.cpu.r[3] = 0x2001_0008;
            s.core1.scs.nvic.write_reg(0xE000_E100, 0x3);
        }
    });
    // Handler: str r1,[r2] (INTR W1C); ldr r0,[r3]; adds r0,#1; str r0,[r3]; sev; bx lr
    load(
        &[0x6011, 0x6818, 0x3001, 0x6018, 0xBF40, 0x4770],
        0x2000_0200,
        &mut sys,
    );
    for irq in 0..2u32 {
        sys.bus
            .sram_mut()
            .load(0x2000_1040 + irq * 4, &0x2000_0201u32.to_le_bytes());
    }
    sys.core0.cpu.r[1] = 0x3;
    sys.core0.cpu.r[2] = 0x4005_4034;
    sys.core0.cpu.r[3] = 0x2001_0000;
    sys.core0.scs.nvic.write_reg(0xE000_E100, 0x3);
    sys.periph.timer.write(Tick(0), 0x38, 0x3); // INTE
    sys.periph.timer.write(Tick(0), 0x10, 3); // ALARM0 @ 3 us
    sys.periph.timer.write(Tick(0), 0x14, 70); // ALARM1 @ 70 us
    sys
}

#[test]
fn both_cores_sleep_woken_by_irq_and_sev() {
    for both_irq in [false, true] {
        eprintln!("both_irq: {both_irq}");
        let mut probe = dual_sleep(both_irq);
        probe.run_until(Tick(10_000));
        let sram = probe.bus.sram();
        assert_eq!(sram.read32(0x2001_0000), Some(2), "core0 took both alarms");
        assert!(sram.read32(0x2001_0004).unwrap() >= 2, "core1 woken by SEV");
        if both_irq {
            assert_eq!(sram.read32(0x2001_0008), Some(2), "core1 took both");
        } else {
            assert_ne!(probe.core1.scs.nvic.pending(), 0, "core1 line latched");
        }
        assert!(probe.batched_ticks() >= 9_000, "both-asleep ticks batched");
        assert!(probe.fused_dual_ticks() > 0);
        check(|| dual_sleep(both_irq), 600);
    }
}

/// An MMIO write by either core ends the batch on that tick, which still
/// runs core 1 (after a core 0 break) and the full settle tail. Loopback
/// SPI0 raises RXIM when the fourth transfer completes.
#[test]
fn mmio_write_by_either_core_ends_batch() {
    // 4 x (strb r1,[r0]; 6 x nop); b .
    let mut writer = Vec::new();
    for _ in 0..4 {
        writer.push(0x7001);
        writer.extend([0xBF00u16; 6]);
    }
    writer.push(0xE7FE);
    // adds r4,#1; b <adds>
    let counter = [0x3401u16, 0xE7FD];
    for core0_writes in [true, false] {
        eprintln!("core0 writes: {core0_writes}");
        let make = || {
            let (c0, c1) = if core0_writes {
                (&writer[..], &counter[..])
            } else {
                (&counter[..], &writer[..])
            };
            let sys = dual(c0, c1, |s| {
                let w = if core0_writes {
                    &mut s.core0.cpu
                } else {
                    &mut s.core1.cpu
                };
                w.r[0] = 0x4003_C008; // SPI0 SSPDR
                w.r[1] = 0x55;
                s.periph.clocks.write(0x48, 1 << 11, WriteKind::Normal); // clk_peri = clk_sys
                s.periph.spi0.write(0x10, 2); // CPSR
                s.periph.spi0.write(0x00, 7); // CR0: 8-bit
                s.periph.spi0.write(0x14, 0x4); // IMSC: RXIM
                s.periph.spi0.write(0x04, 0x3); // CR1: LBM | SSE
            });
            settled(sys)
        };
        check_spi_rx_window(make);
    }
}

/// Window preconditions that involve core 1, poked from the host between
/// `run_until` calls: an enabled pending IRQ (must be taken on the next
/// settle), a debug halt (core 1 must not step), and a disabled pending
/// IRQ on either core (inert for `check_pending_irqs`, so windows open).
#[test]
fn core1_window_preconditions() {
    // adds r4,#1; b <adds>
    let counter = [0x3401u16, 0xE7FD];
    let base = || {
        let mut sys = dual(&counter, &counter, |_| {});
        // IRQ 5 -> handler: adds r5,#1; bx lr
        load(&[0x3501, 0x4770], 0x2000_0200, &mut sys);
        sys.bus
            .sram_mut()
            .load(0x2000_1054, &0x2000_0201u32.to_le_bytes());
        settled(sys)
    };
    let enabled_pending = move || {
        let mut sys = base();
        sys.core1.scs.nvic.write_reg(0xE000_E100, 1 << 5);
        sys.core1.scs.nvic.set_pending(5);
        sys
    };
    let mut probe = enabled_pending();
    probe.run_until(Tick(50));
    assert_eq!(probe.core1.cpu.r[5], 1, "core1 took IRQ 5");
    check(enabled_pending, 100);

    let halted = move || {
        let mut sys = base();
        sys.halt(1);
        sys
    };
    let mut probe = halted();
    let r4 = probe.core1.cpu.r[4];
    probe.run_until(Tick(500));
    assert_eq!(probe.core1.cpu.r[4], r4, "halted core1 did not step");
    check(halted, 100);

    // Core 1 stalled mid-exception-entry: both cores take timer IRQ 0 on
    // the same tick, core 0's stacking owns every bank, so core 1's entry
    // is deferred. The host then clears core 1's pending bit, which leaves
    // it stalled (`step_one` never steps it again) with no IRQ pending, so
    // only the stalled-entry condition keeps windows from stepping it.
    let stalled_entry = move || {
        let mut sys = base();
        // Handler: str r1,[r2] (INTR W1C); bx lr
        load(&[0x6011, 0x4770], 0x2000_0300, &mut sys);
        sys.bus
            .sram_mut()
            .load(0x2000_1040, &0x2000_0301u32.to_le_bytes());
        for cpu in [&mut sys.core0.cpu, &mut sys.core1.cpu] {
            cpu.r[1] = 0x1;
            cpu.r[2] = 0x4005_4034;
        }
        sys.core0.scs.nvic.write_reg(0xE000_E100, 0x1);
        sys.core1.scs.nvic.write_reg(0xE000_E100, 0x1);
        let now = sys.current_tick;
        sys.periph.timer.write(now, 0x38, 0x1); // INTE alarm0
        sys.periph.timer.write(now, 0x10, 3); // ALARM0 @ 3 us
        while sys.core0.active_exception_depth() == 0 {
            sys.step_one();
        }
        assert_eq!(sys.core1.active_exception_depth(), 0, "core1 deferred");
        sys.core1.scs.nvic.clear_pending(0);
        sys
    };
    let mut probe = stalled_entry();
    let r4 = probe.core1.cpu.r[4];
    probe.run_until(Tick(probe.current_tick.0 + 1_000));
    assert_eq!(probe.core1.cpu.r[4], r4, "stalled core1 did not step");
    check(stalled_entry, 100);

    for core in [0, 1] {
        let disabled_pending = move || {
            let mut sys = base();
            if core == 0 {
                sys.core0.scs.nvic.set_pending(5);
            } else {
                sys.core1.scs.nvic.set_pending(5);
            }
            sys
        };
        let mut probe = disabled_pending();
        probe.run_until(Tick(1_000));
        assert!(
            probe.batched_ticks() >= 900,
            "core{core}: disabled pending IRQ refused windows"
        );
        check(disabled_pending, 100);
    }
}

#[test]
fn pio_fractional_delay_and_sideset() {
    let make = || {
        let mut sys = settled(parked_loop());
        sys.write_io_bank0(0x4001_4004, 6);
        // Side-set bit 12 drives GPIO0; bit 9 inserts two delay cycles.
        pio_program(&mut sys, 0, &[0xF201, 0xE200], 1);
        let now = sys.current_tick;
        let pio = &mut sys.periph.pio0;
        pio.write_reg(0x0C8, (1 << 16) | 0x40 << 8, WriteKind::Normal, now);
        pio.write_reg(0x0DC, (1 << 29) | (1 << 26), WriteKind::Normal, now);
        sys.step_one();
        sys
    };
    let mut probe = make();
    let mut levels = Vec::new();
    for _ in 0..40 {
        probe.step_one();
        levels.push(probe.periph.pio0.gpio_out() & 1);
    }
    assert!(levels.contains(&0) && levels.contains(&1));
    assert_eq!(probe.periph.pio0.clkdiv[0].frac, 0x40);
    assert_eq!(probe.periph.pio0.sideset_count_hw[0], 1);
    check(make, 250);
}

#[test]
fn pio_two_sms_irq_wait_and_autopull() {
    let irq_pair = || {
        let mut sys = settled(parked_loop());
        let pio = &mut sys.periph.pio0;
        pio.instr_mem[..4].copy_from_slice(&[0xC004, 0x0000, 0x20C4, 0x0002]);
        pio.sm_config[0].wrap_top = 1;
        pio.sm_config[1].wrap_bottom = 2;
        pio.sm_config[1].wrap_top = 3;
        pio.sm[1].pc = 2;
        pio.clkdiv[0].int = 1;
        pio.clkdiv[1].int = 3;
        pio.clkdiv[1].frac = 0xC0;
        pio.set_ctrl(3, sys.current_tick);
        sys
    };
    let mut probe = irq_pair();
    probe.run_until(Tick(300));
    assert!(probe.batched_ticks() > 0);
    assert_ne!(probe.periph.pio0.sm[1].pc, 2);
    check(irq_pair, 250);

    let autopull = || {
        let mut sys = parked_loop();
        load(&[0x6008, 0x681A, 0xE7FC], 0x2000_0000, &mut sys);
        pio_program(&mut sys, 0, &[0x6020, 0x0000], 2); // OUT X,32; JMP 0
        let now = sys.current_tick;
        sys.periph
            .pio0
            .write_reg(0x0D0, (1 << 17) | (1 << 19), WriteKind::Normal, now);
        sys.periph
            .pio0
            .write_reg(0x010, 0x1234_5678, WriteKind::Normal, now);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.r[0] = 0x1234_5678;
        sys.core0.cpu.r[1] = 0x5020_0010;
        sys.core0.cpu.r[3] = 0x5020_0004;
        sys
    };
    let mut probe = autopull();
    probe.run_until(Tick(300));
    assert_eq!(probe.periph.pio0.sm[0].x, 0x1234_5678);
    check(autopull, 250);
}

#[test]
fn pio_host_wait_gpio_and_forced_exec_segments() {
    let make = || {
        let mut sys = settled(parked_loop());
        pio_program(&mut sys, 0, &[0x2082, 0xE021, 0x2002, 0xE020], 1);
        sys
    };
    let mut proof = make();
    proof.run_until(Tick(50));
    assert_eq!(proof.periph.pio0.sm[0].pc, 0, "WAIT GPIO2 is stalled low");
    proof.set_gpio_input(1 << 2);
    proof.run_until(Tick(60));
    assert_eq!(proof.periph.pio0.sm[0].x, 1, "high input released WAIT");
    let mut reference = make();
    let mut candidate = make();
    for target in (37..=777).step_by(37) {
        let input = if (target / 37) % 2 == 0 { 1 << 2 } else { 0 };
        reference.set_gpio_input(input);
        candidate.set_gpio_input(input);
        if target % 111 == 0 {
            for sys in [&mut reference, &mut candidate] {
                sys.periph
                    .pio0
                    .write_reg(0x0D8, 0xE021, WriteKind::Normal, sys.current_tick);
                assert_eq!(sys.periph.pio0.sm[0].x, 1, "forced SET X,1 executed");
            }
        }
        while reference.current_tick.0 < target {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("host PIO tick {target}"));
    }
    assert!(candidate.batched_ticks() > 0);
}

#[test]
fn pio_cpu_midrun_control_writes() {
    for (address, value, initially_enabled) in [
        (0x5020_012C, 1 << 8, true),                  // IRQ0_INTE
        (0x5020_0000, 1, false),                      // CTRL SM0_ENABLE
        (0x5020_0000, 1 | (1 << 4) | (1 << 8), true), // CLKDIV_RESTART + SM_RESTART
    ] {
        let make = || {
            let mut sys = parked_loop();
            // movs r2,#30; subs r2,#1; bne back; str r0,[r1]; b .
            load(
                &[0x221E, 0x3A01, 0xD1FD, 0x6008, 0xE7FE],
                0x2000_0000,
                &mut sys,
            );
            sys = settled(sys);
            if initially_enabled {
                pio_program(&mut sys, 0, &[0xE001, 0xE000], 1);
            } else {
                pio_program(&mut sys, 0, &[0xE001, 0xE000], 1);
                sys.periph
                    .pio0
                    .write_reg(0, 0, WriteKind::Normal, sys.current_tick);
            }
            sys.core0.cpu.pc = 0x2000_0000;
            sys.core0.cpu.r[0] = value;
            sys.core0.cpu.r[1] = address;
            sys
        };
        let mut probe = make();
        probe.run_until(Tick(60));
        assert!(probe.batched_ticks() > 0);
        probe.run_until(Tick(150));
        assert_eq!(probe.core0.cpu.r[2], 0, "countdown completed");
        assert_eq!(probe.core0.cpu.pc, 0x2000_0008, "store was executed");
        let after_write_batches = probe.batched_ticks();
        probe.run_until(Tick(300));
        if address == 0x5020_012C {
            assert_ne!(probe.periph.pio0.read_reg(0x12C), 0);
            assert_eq!(
                probe.batched_ticks(),
                after_write_batches,
                "routed IRQ closed the inline window"
            );
        } else {
            assert!(probe.periph.pio0.next_due().is_some());
        }
        check(make, 250);
    }
}

fn smc_push_or_stm(push: bool) -> Rp2040System {
    let mut sys = Rp2040System::new();
    load(
        &[
            if push { 0xb401 } else { 0xc201 },
            0x2401,
            0xbf00,
            if push { 0xb001 } else { 0x3a04 },
            0x3001,
            0xe7f9,
        ],
        0x2000_00fe,
        &mut sys,
    );
    sys.core0.cpu.pc = 0x2000_00fe;
    sys.core0.cpu.sp_main = 0x2000_0104;
    sys.core0.cpu.r[0] = 0xbf00_2401;
    sys.core0.cpu.r[2] = 0x2000_0100;
    sys
}

#[test]
fn fused_push_and_stm_smc_match_every_tick() {
    for push in [true, false] {
        compare_every_tick(|| smc_push_or_stm(push), 8);
        let mut sys = smc_push_or_stm(push);
        sys.run_until(Tick(8));
        assert_eq!(sys.core0.cpu.r[4], 2, "push={push}");
        assert!(sys.fused_ticks() > 0, "push={push}");
    }
}

fn partial_stm_smc() -> Rp2040System {
    let mut sys = Rp2040System::new();
    load(&[0x3301, 0x6032, 0xe7fc], 0x2000_0000, &mut sys);
    load(&[0xbf00, 0xc022, 0xe7fe], 0x2000_0400, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.sp_main = 0x2004_0000;
    sys.launch_core1(0x2000_0400, 0x2004_1000, 0x1000_0000);
    sys.core0.cpu.r[6] = 0x2000_2004;
    sys.core1.cpu.r[0] = 0x2000_0000;
    sys.core1.cpu.r[1] = 0x6032_3401;
    sys.core1.cpu.r[5] = 0xe7fc;
    sys
}

#[test]
fn partial_stm_rollback_smc_matches_every_tick() {
    compare_every_tick(partial_stm_smc, 14);
    let mut sys = partial_stm_smc();
    sys.run_until(Tick(14));
    assert!(sys.bus.contention_count() > 0);
    assert!(sys.core0.cpu.r[4] > 0);
}

#[test]
fn alarm_arrival_in_instruction_heavy_loop_matches_each_tick() {
    // 125 ticks per us against a 6-instruction loop: each us lands on a
    // different loop phase.
    for us in 1..=3 {
        let make = || {
            let mut sys = Rp2040System::new();
            // ADDS; EORS; STR; MULS; SUBS; BNE, repeated until r0 is zero.
            load(
                &[0x3401, 0x406c, 0x6031, 0x436c, 0x3801, 0xd1f9],
                0x2000_0000,
                &mut sys,
            );
            load(
                &[0x6011, 0x681c, 0x3401, 0x601c, 0x4770],
                0x2000_0200,
                &mut sys,
            );
            sys.bus
                .sram_mut()
                .load(0x2000_1040, &0x2000_0201u32.to_le_bytes());
            sys.core0.cpu.pc = 0x2000_0000;
            sys.core0.cpu.sp_main = 0x2004_0000;
            sys.core0.cpu.r[0] = 255;
            sys.core0.cpu.r[1] = 1;
            sys.core0.cpu.r[2] = 0x4005_4034;
            sys.core0.cpu.r[3] = 0x2001_0000;
            sys.core0.cpu.r[5] = 3;
            sys.core0.cpu.r[6] = 0x2001_0004;
            sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
            sys.core0.scs.nvic.write_reg(0xE000_E100, 1);
            sys.periph.timer.write(Tick(0), 0x38, 1);
            sys.periph.timer.write(Tick(0), 0x10, us);
            sys
        };
        compare_every_tick(make, 400);
        let mut sys = make();
        sys.run_until(Tick(400));
        assert!(
            sys.bus.sram().read32(0x2001_0000).unwrap() > 0,
            "alarm {us}us did not fire"
        );
    }
}

#[test]
fn pio_poll_firmware_stays_in_batch() {
    for name in ["pio_ws2812", "pio_uart_tx"] {
        let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name) else {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{name}: toolchain unavailable"
            ));
            continue;
        };
        compare_every_tick(|| elf_system(&elf), 1_000);
        compare(
            elf_system(&elf),
            elf_system(&elf),
            &[3_000, 10_000, 40_000, 200_000],
        );
        let mut probe = elf_system(&elf);
        probe.run_until(Tick(200_000));
        assert!(probe.fused_ticks() > 100_000, "{name}: fused loop ran");
        assert!(
            probe.batch_exits() < 2_000,
            "{name}: too many slow exits: {}",
            probe.batch_exits()
        );
        assert!(
            probe.poll_ff_ticks() > 100_000,
            "{name}: polling loop fast-forwarded: {}",
            probe.poll_ff_ticks()
        );
    }
}

/// Core 0 runs `code` at 0x2000_0000 with registers preset by `regs`
/// (index, value). PIO0 SM0 runs `program` with `divider`.
fn poll_loop(code: &[u16], regs: &[(usize, u32)], program: &[u16], divider: u32) -> Rp2040System {
    let mut sys = settled(parked_loop());
    pio_program(&mut sys, 0, program, divider);
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    for &(reg, value) in regs {
        sys.core0.cpu.r[reg] = value;
    }
    sys
}

const SLOW_PULL: [u16; 2] = [0x80A0, 0xBF42];
const FAST_PULL: [u16; 1] = [0x8080];

const FSTAT: u32 = 0x5020_0004;
const FLEVEL: u32 = 0x5020_000C;
const TXF0: u32 = 0x5020_0010;
const FSTAT_TXFULL: u32 = 1 << 16;

const FSTAT_WORD: [u16; 6] = [0x680A, 0x4202, 0xD1FC, 0x6023, 0x3301, 0xE7F9];
const FSTAT_BYTE: [u16; 6] = [0x788A, 0x4202, 0xD1FC, 0x6023, 0x3301, 0xE7F9];
const FSTAT_HALF: [u16; 6] = [0x884A, 0x4202, 0xD1FC, 0x6023, 0x3301, 0xE7F9];
const FLEVEL_POLL: [u16; 7] = [0x680A, 0x4002, 0x2A04, 0xD0FB, 0x6023, 0x3301, 0xE7F8];
const WS2812_STYLE: [u16; 7] = [0x4664, 0x6822, 0x4202, 0xD1FB, 0x602B, 0x3301, 0xE7F8];
const TIMEOUT_POLL: [u16; 7] = [0x680A, 0x3D01, 0x4202, 0xD1FB, 0x6023, 0x3301, 0xE7F8];
const STORE_POLL: [u16; 7] = [0x680A, 0x602A, 0x4202, 0xD1FB, 0x6023, 0x3301, 0xE7F8];
const TWO_READS: [u16; 7] = [0x680A, 0x680E, 0x4202, 0xD1FB, 0x6023, 0x3301, 0xE7F8];

const FSTAT_WORD_REGS: [(usize, u32); 4] = [(0, FSTAT_TXFULL), (1, FSTAT), (3, 0), (4, TXF0)];

type PollCase<'a> = (&'a str, &'a [u16], &'a [(usize, u32)]);

#[test]
fn poll_ff_matches_step_one_and_skips() {
    let cases: &[PollCase<'_>] = &[
        ("fstat_word", &FSTAT_WORD, &FSTAT_WORD_REGS),
        (
            "fstat_byte",
            &FSTAT_BYTE,
            &[(0, 1), (1, FSTAT), (3, 0), (4, TXF0)],
        ),
        (
            "fstat_half",
            &FSTAT_HALF,
            &[(0, 1), (1, FSTAT), (3, 0), (4, TXF0)],
        ),
        (
            "fstat_xor",
            &FSTAT_WORD,
            &[(0, FSTAT_TXFULL), (1, 0x5020_1004), (3, 0), (4, TXF0)],
        ),
        (
            "flevel",
            &FLEVEL_POLL,
            &[(0, 0xF), (1, FLEVEL), (3, 0), (4, TXF0)],
        ),
        (
            "ws2812_style",
            &WS2812_STYLE,
            &[(0, FSTAT_TXFULL), (3, 0), (5, TXF0), (12, FSTAT)],
        ),
    ];
    for &(name, code, regs) in cases {
        for divider in [1, 3] {
            let make = || poll_loop(code, regs, &SLOW_PULL, divider);
            check(make, 300);
            let mut probe = make();
            probe.run_until(Tick(probe.current_tick.0 + 20_000));
            assert!(
                probe.poll_ff_ticks() > 10_000,
                "{name} div {divider}: {}",
                probe.poll_ff_ticks()
            );
            assert!(
                probe.core0.cpu.r[3] > 0,
                "{name} div {divider}: loop never pushed a word"
            );
        }
    }
}

#[test]
fn poll_ff_fast_pio_matches_step_one() {
    for divider in [1, 2] {
        let make = || poll_loop(&FSTAT_WORD, &FSTAT_WORD_REGS, &FAST_PULL, divider);
        check(make, 300);
    }
}

#[test]
fn poll_ff_with_timer_alarms_armed() {
    let make = || {
        let mut sys = poll_loop(&FSTAT_WORD, &FSTAT_WORD_REGS, &SLOW_PULL, 1);
        // Alarms at 20/60/120 us (2500/7500/15000 ticks). INTE stays 0, so
        // they set RAW_INTS but never enter an exception handler.
        sys.periph.timer.write(Tick(0), 0x38, 0);
        let now_us = (sys.current_tick.0 / 125) as u32;
        for (offset, at_us) in [(0x10, 20), (0x14, 60), (0x18, 120)] {
            sys.periph.timer.write(Tick(0), offset, now_us + at_us);
        }
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(
        probe.poll_ff_ticks() > 5_000,
        "armed alarms without IRQs must still fast-forward: {}",
        probe.poll_ff_ticks()
    );
    assert!(probe.core0.cpu.r[3] > 0, "loop never pushed a word");
}

/// Handler for TIMER_IRQ_0, entered from the poll loop. It uses only r0-r3
/// (stacked by exception entry), leaving r4 (the TXF0 pointer) untouched.
/// Literal loads use Align(PC+4, 4) + imm8*4, hence `#12` for both literals
/// (stored at 0x210 and 0x214, after the eight instructions).
const TIMER_IRQ_HANDLER: [u16; 12] = [
    0x4803, // ldr r0, [pc, #12] -> 0x4005_4034 (TIMER INTR)
    0x2101, // movs r1, #1
    0x6001, // str r1, [r0]  (clear TIMER INTR bit 0)
    0x4803, // ldr r0, [pc, #12] -> 0x2001_0000 (IRQ counter)
    0x6802, // ldr r2, [r0]
    0x3201, // adds r2, #1
    0x6002, // str r2, [r0]
    0x4770, // bx lr
    0x4034, 0x4005, // 0x4005_4034
    0x0000, 0x2001, // 0x2001_0000
];

#[test]
fn poll_ff_timer_irq_mid_skip() {
    for us in [3, 7, 13, 41, 100] {
        let make = || {
            let mut sys = poll_loop(&FSTAT_WORD, &FSTAT_WORD_REGS, &SLOW_PULL, 1);
            load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
            sys.bus
                .sram_mut()
                .load(0x2000_1040, &0x2000_0201u32.to_le_bytes());
            sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
            sys.core0.scs.nvic.write_reg(0xE000_E100, 1);
            sys.periph.timer.write(Tick(0), 0x38, 1);
            let now_us = (sys.current_tick.0 / 125) as u32;
            sys.periph.timer.write(Tick(0), 0x10, now_us + us);
            sys
        };
        check(make, 300);
        let mut probe = make();
        let start = probe.current_tick.0;
        probe.run_until(Tick(start + 20_000));
        assert!(
            probe.bus.sram().read32(0x2001_0000).unwrap() > 0,
            "alarm {us}us did not fire"
        );
        assert!(
            probe.poll_ff_ticks() > 5_000,
            "{us}us: timer IRQ must not disable fast-forward: {}",
            probe.poll_ff_ticks()
        );
    }
}

/// Core 0 spins on PIO0 FSTAT TXEMPTY (bit 24); PIO0 SM0 is disabled so the
/// bit never clears. PIO1 SM0 runs a no-op at clkdiv 0xFFFF, so the next PIO
/// deadline is far beyond the batch window.
fn far_pio_poll(alarm_us: Option<u32>) -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(&[0x680A, 0x4202, 0xD1FC], 0x2000_0000, &mut sys); // ldr; tst; bne
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[0] = 1 << 24;
    sys.core0.cpu.r[1] = FSTAT;
    pio_program(&mut sys, 1, &[0xA042], 0xFFFF); // PIO1: MOV y, y
    if let Some(us) = alarm_us {
        let now_us = (sys.current_tick.0 / 125) as u32;
        sys.periph.timer.write(Tick(0), 0x10, now_us + us);
    }
    sys
}

#[test]
fn poll_ff_far_pio_deadline_window_end() {
    let variants: &[(&str, Option<u32>)] = &[("no alarm", None), ("alarm", Some(40))];
    for &(name, alarm_us) in variants {
        let make = || far_pio_poll(alarm_us);
        check(make, 300);
        let mut probe = make();
        let start = probe.current_tick.0;
        probe.run_until(Tick(start + 20_000));
        assert!(
            probe.poll_ff_ticks() > 10_000,
            "{name}: far PIO deadline must not stop fast-forward: {}",
            probe.poll_ff_ticks()
        );
    }
}

#[test]
fn poll_ff_rx_fifo_not_empty() {
    // ldr r2,[r1] (FSTAT); tst r2,r0 (RXEMPTY); bne back;
    // ldr r2,[r4] (pop RXF0); adds r3,#1; b back.
    const RX_POLL: [u16; 6] = [0x680A, 0x4202, 0xD1FC, 0x6822, 0x3301, 0xE7F9];
    const RX_POLL_REGS: [(usize, u32); 4] = [(0, 1 << 8), (1, FSTAT), (3, 0), (4, 0x5020_0020)];
    for divider in [1, 3] {
        let make = || poll_loop(&RX_POLL, &RX_POLL_REGS, &[0x9F20], divider); // PUSH block [31]
        check(make, 300);
        let mut probe = make();
        let start = probe.current_tick.0;
        probe.run_until(Tick(start + 20_000));
        assert!(
            probe.poll_ff_ticks() > 5_000,
            "div {divider}: RX-empty wait must fast-forward: {}",
            probe.poll_ff_ticks()
        );
        assert!(probe.core0.cpu.r[3] > 0, "RX FIFO never yielded a word");
    }
}

#[test]
fn poll_ff_fractional_clkdiv() {
    for frac in [0x01u32, 0x80, 0xA0, 0xFF] {
        let make = || {
            let mut sys = poll_loop(&FSTAT_WORD, &FSTAT_WORD_REGS, &SLOW_PULL, 1);
            sys.periph.pio0.write_reg(
                0x0C8,
                (2 << 16) | (frac << 8),
                WriteKind::Normal,
                sys.current_tick,
            );
            sys.step_one();
            sys
        };
        check(make, 300);
        let mut probe = make();
        let start = probe.current_tick.0;
        probe.run_until(Tick(start + 20_000));
        assert!(
            probe.poll_ff_ticks() > 5_000,
            "frac {frac:#04x}: fractional clkdiv must still fast-forward: {}",
            probe.poll_ff_ticks()
        );
    }
}

#[test]
fn poll_ff_fdebug_and_other_block() {
    // ldr r2,[r1] (FDEBUG); tst r2,r0 (TXSTALL); beq back;
    // str r0,[r1] (clear FDEBUG); str r3,[r4] (push a word); adds r3,#1; b back.
    const FDEBUG_POLL: [u16; 7] = [0x680A, 0x4202, 0xD0FC, 0x6008, 0x6023, 0x3301, 0xE7F8];
    const FDEBUG_REGS: [(usize, u32); 4] = [(0, 1 << 24), (1, 0x5020_0008), (3, 0), (4, TXF0)];
    let make = || {
        let mut sys = poll_loop(&FDEBUG_POLL, &FDEBUG_REGS, &SLOW_PULL, 1);
        pio_program(&mut sys, 1, &FAST_PULL, 5);
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(
        probe.poll_ff_ticks() > 5_000,
        "FDEBUG TXSTALL poll must fast-forward: {}",
        probe.poll_ff_ticks()
    );
    assert!(probe.core0.cpu.r[3] > 0, "TXSTALL never observed");

    const PIO1_REGS: [(usize, u32); 4] = [
        (0, FSTAT_TXFULL),
        (1, 0x5030_0004),
        (3, 0),
        (4, 0x5030_0010),
    ];
    let make = || {
        let mut sys = poll_loop(&FSTAT_WORD, &PIO1_REGS, &SLOW_PULL, 7);
        pio_program(&mut sys, 1, &SLOW_PULL, 1);
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(
        probe.poll_ff_ticks() > 5_000,
        "PIO1 FSTAT poll must fast-forward: {}",
        probe.poll_ff_ticks()
    );
    assert!(probe.core0.cpu.r[3] > 0, "PIO1 TXF never filled");
}

#[test]
fn poll_ff_side_effecting_read_never_skips() {
    // ldr r2,[r4] pops RXF0 (a side effect, not a pollable status read);
    // tst r2,r0; beq back; b back.
    const RX_POP_SPIN: [u16; 4] = [0x6822, 0x4202, 0xD0FC, 0xE7FC];
    const RX_POP_REGS: [(usize, u32); 3] = [(0, 1), (2, 0), (4, 0x5020_0020)];
    let make = || poll_loop(&RX_POP_SPIN, &RX_POP_REGS, &SLOW_PULL, 1);
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert_eq!(
        probe.poll_ff_ticks(),
        0,
        "a side-effecting RXF0 pop must never be skipped"
    );
}

#[test]
fn poll_ff_dual_core_never_skips() {
    // Fast-forward is single-core only: the dual-core fused loop runs both
    // cores lockstep and has no poll-lap shortcut.
    let make = || {
        let mut sys = dual(&FSTAT_WORD, &STORE_LOOP, |s| {
            for &(reg, value) in &FSTAT_WORD_REGS {
                s.core0.cpu.r[reg] = value;
            }
            s.core1.cpu.r[2] = TXF0;
        });
        pio_program(&mut sys, 0, &SLOW_PULL, 1);
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert_eq!(
        probe.poll_ff_ticks(),
        0,
        "dual core must never fast-forward"
    );
}

/// A launched core 1 parked in WFE must not disable the single-core poll
/// fast-forward: while it sleeps, each window tick is a single-core tick.
#[test]
fn poll_ff_sleeping_core1_matches_step_one_and_skips() {
    let make = || {
        let mut sys = dual(&FSTAT_WORD, &[0xBF20, 0xE7FE], |s| {
            for &(reg, value) in &FSTAT_WORD_REGS {
                s.core0.cpu.r[reg] = value;
            }
        });
        pio_program(&mut sys, 0, &SLOW_PULL, 1);
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(probe.core1.is_wfe_sleeping(), "core 1 must stay asleep");
    assert!(
        probe.poll_ff_ticks() > 10_000,
        "sleeping core 1 must not block fast-forward: {}",
        probe.poll_ff_ticks()
    );
    assert!(probe.core0.cpu.r[3] > 0, "core 0 never pushed a word");
}

/// Core 0's SEV wakes core 1 on the same tick even when the instruction
/// executed in a single-core window.
#[test]
fn sev_wakes_sleeping_core1_from_single_core_window() {
    let sender: Vec<u16> = [0xBF00u16; 5].into_iter().chain([0xBF40, 0xE7F8]).collect();
    let waiter = [0xBF20u16, 0x3401, 0xE7FC]; // wfe; adds r4,#1; b <wfe>
    let make = || dual(&sender, &waiter, |_| {});
    check(make, 300);
    let mut probe = make();
    probe.run_until(Tick(3_000));
    assert!(probe.core1.cpu.r[4] > 100, "core 1 ran after SEV");
}

/// A FIFO push from core 0 wakes core 1's blocking pop loop inside a
/// single-core window.
#[test]
fn fifo_push_wakes_sleeping_core1_from_single_core_window() {
    // adds r1,#1; str r1,[r0,#0x54] (FIFO_WR); nop x8; b <adds>
    let pusher: Vec<u16> = [0x3101u16, 0x6541]
        .into_iter()
        .chain([0xBF00; 8])
        .chain([0xE7F4])
        .collect();
    // wfe; ldr r2,[r0,#0x50] (FIFO_ST); lsrs r2,r2,#1; bcc <wfe>;
    // ldr r3,[r0,#0x58] (FIFO_RD); str r3,[r5]; adds r6,#1; b <ldr FIFO_ST>
    let popper = [
        0xBF20u16, 0x6D02, 0x0852, 0xD3FB, 0x6D83, 0x602B, 0x3601, 0xE7F8,
    ];
    let make = || {
        dual(&pusher, &popper, |s| {
            for cpu in [&mut s.core0.cpu, &mut s.core1.cpu] {
                cpu.r[0] = 0xD000_0000;
                cpu.r[5] = 0x2001_0000;
            }
        })
    };
    check(make, 200);
    let mut probe = make();
    probe.run_until(Tick(3_000));
    assert!(probe.core1.cpu.r[6] > 100, "core 1 drained FIFO words");
    assert_eq!(
        probe.bus.sram().read32(0x2001_0000),
        Some(probe.core1.cpu.r[6]),
        "words drained in order"
    );
}

/// DMA completion with an IRQ enabled on core 1 escapes the inline-DMA
/// window and wakes core 1, which is otherwise asleep in WFE.
#[test]
fn dma_irq_wakes_sleeping_core1_from_single_core_window() {
    // ldr r0,[pc,#4] -> DMA INTR; movs r1,#1; str r1,[r0] (W1C); bx lr
    const HANDLER: [u16; 6] = [0x4801, 0x2101, 0x6001, 0x4770, 0x0400, 0x5000];
    let waiter = [0xBF20u16, 0x3401, 0xE7FC]; // wfe; adds r4,#1; b <wfe>
    let make = || {
        let mut sys = dual(&[0xE7FE], &waiter, |s| {
            s.core1.scs.nvic.write_reg(0xE000_E100, 1 << 11); // DMA_IRQ_0
        });
        load(&HANDLER, 0x2000_0200, &mut sys);
        sys.bus
            .sram_mut()
            .load(0x2000_106C, &0x2000_0201u32.to_le_bytes());
        sys.bus.sram_mut().write32(0x2001_0000, 0x1234_5678);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 1, 2, 0x3f, 0);
        sys.dma.write_reg(0x404, 1, WriteKind::Normal);
        sys
    };
    check(make, 40);
    let mut probe = make();
    probe.run_until(Tick(60));
    assert!(probe.core1.cpu.r[4] > 0, "core 1 never took the DMA IRQ");
    assert_eq!(probe.bus.sram().read32(0x2002_0000), Some(0x1234_5678));
}

#[test]
fn poll_ff_rejects_non_fixed_points() {
    let cases: &[PollCase<'_>] = &[
        (
            "timeout_poll",
            &TIMEOUT_POLL,
            &[
                (0, FSTAT_TXFULL),
                (1, FSTAT),
                (3, 0),
                (4, TXF0),
                (5, 1_000_000),
            ],
        ),
        (
            "store_poll",
            &STORE_POLL,
            &[
                (0, FSTAT_TXFULL),
                (1, FSTAT),
                (3, 0),
                (4, TXF0),
                (5, 0x2001_0000),
            ],
        ),
        ("two_reads", &TWO_READS, &FSTAT_WORD_REGS),
    ];
    for &(name, code, regs) in cases {
        let make = || poll_loop(code, regs, &SLOW_PULL, 1);
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(probe.current_tick.0 + 20_000));
        assert_eq!(probe.poll_ff_ticks(), 0, "{name}");
    }
}

/// An inline-DMA window with a memory-to-memory channel still runs the
/// polling fast-forward: the DMA events are replayed in the fast-forward and
/// the skipped CPU instructions still match `step_one` exactly.
#[test]
fn poll_ff_runs_in_inline_dma_window() {
    let make = || {
        let mut sys = poll_loop(&FSTAT_WORD, &FSTAT_WORD_REGS, &SLOW_PULL, 1);
        sys.bus.sram_mut().write32(0x2002_0000, 0x55);
        dma_channel(
            &mut sys,
            0,
            0x2002_0000,
            0x2003_0000,
            50_000,
            2,
            0x3f,
            0, // fixed addresses: stays busy without leaving SRAM
        );
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 2_000));
    assert!(
        probe.poll_ff_ticks() > 1_000,
        "inline-DMA window must fast-forward: {}",
        probe.poll_ff_ticks()
    );
}

const FSTAT_WORD_PADDED: [u16; 7] = [0xBF00, 0x680A, 0x4202, 0xD1FC, 0x6023, 0x3301, 0xE7F9];

/// Core 0 spins on PIO0 FSTAT.TXFULL of SM1 while DMA channel 0 feeds SM0's
/// TX FIFO paced by DREQ_PIO0_TX0 (like `dma_pio_uart`), or transfers
/// memory-to-memory every tick when `unpaced`. `padded` lengthens the spin
/// lap by one NOP so reads and DMA slots coincide at a different phase.
fn dma_pio_poll(clkdiv: u32, unpaced: bool, padded: bool) -> Rp2040System {
    let mut sys = settled(parked_loop());
    pio_program(&mut sys, 0, &FAST_PULL, clkdiv);
    let code = if padded {
        &FSTAT_WORD_PADDED[..]
    } else {
        &FSTAT_WORD[..]
    };
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[0] = 1 << 17;
    sys.core0.cpu.r[1] = FSTAT;
    sys.core0.cpu.r[3] = 0;
    sys.core0.cpu.r[4] = 0x5020_0014; // TXF1
    for _ in 0..4 {
        sys.periph.pio0.fifo[1].tx_push(0xDEAD_BEEF);
    }
    for i in 0..16u32 {
        sys.bus
            .sram_mut()
            .write32(0x2001_0000 + i * 4, 0x1000_0000 + i);
    }
    if unpaced {
        dma_channel(
            &mut sys,
            0,
            0x2001_0000,
            0x2002_0000,
            100_000,
            2,
            0x3f,
            (1 << 4) | (1 << 5),
        );
    } else {
        dma_channel(&mut sys, 0, 0x2001_0000, TXF0, 100_000, 2, 0, 1 << 4);
    }
    sys
}

#[test]
fn poll_ff_inline_dma_pio_fstat_matches_step_one_and_skips() {
    let make = || dma_pio_poll(1, false, false);
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(
        probe.poll_ff_ticks() > 10_000,
        "inline-DMA poll must fast-forward: {}",
        probe.poll_ff_ticks()
    );
}

#[test]
fn poll_ff_inline_dma_read_on_dma_slot_matches_step_one() {
    for clkdiv in [1, 3] {
        for padded in [false, true] {
            let make = || dma_pio_poll(clkdiv, false, padded);
            check(make, 200);
        }
    }
}

#[test]
fn poll_ff_inline_dma_unpaced_matches_step_one_and_skips() {
    let make = || dma_pio_poll(1, true, false);
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(
        probe.poll_ff_ticks() > 10_000,
        "unpaced DMA must still fast-forward: {}",
        probe.poll_ff_ticks()
    );
}

/// A poll loop that also writes SRAM contends with a bank-hungry DMA channel.
/// The lap stores to SRAM, so it is never proven and the fast-forward never
/// runs here: the stalled slot is processed once by the ordinary inline-DMA
/// loop instead. Inside a skip the lap never writes, and `reset_banks()` runs
/// before the DMA slot, so the stall branch of `ff_event_tick` can only be
/// reached by DMA contending with itself — which this test does not exercise.
#[test]
fn poll_ff_inline_dma_bank_stall_matches_step_one() {
    // ldr r2,[r1] (FSTAT); tst r2,r0 (mask 0, never taken); str r3,[r5];
    // adds r3,#1; b back. The store claims the bank DMA wants to read.
    const POLL_STORE: [u16; 6] = [0x680A, 0x4202, 0xD1FC, 0x602B, 0x3301, 0xE7F9];
    let make = || {
        let mut sys = poll_loop(
            &POLL_STORE,
            &[(0, 0), (1, FSTAT), (3, 1), (5, 0x2001_0000)],
            &SLOW_PULL,
            1,
        );
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 80, 2, 0x3f, 0);
        sys
    };
    check(make, 120);
    let mut probe = make();
    probe.run_until(Tick(probe.current_tick.0 + 1_000));
    #[cfg(feature = "profile")]
    assert!(
        probe.profile.dma_stalls > 0,
        "DMA must stall on the CPU bank"
    );
}

/// A DMA write into a fetched code line marks the code dirty. The fast-forward
/// finishes that event tick, stops at the next tick and lets the caller flush
/// the decode cache, exactly as the ordinary inline-DMA loop does.
#[test]
fn poll_ff_inline_dma_code_dirty_stops_at_event() {
    let make = || {
        let mut sys = settled(parked_loop());
        load(&FIFO_ST_POLL, 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.r[0] = 1; // FIFO_ST.VLD
        sys.core0.cpu.r[1] = FIFO_ST;
        pio_program(&mut sys, 0, &FAST_PULL, 1);
        for _ in 0..4 {
            sys.periph.pio0.fifo[0].tx_push(0);
        }
        // Restore the first two instructions on every transfer.
        sys.bus.sram_mut().write32(0x2001_0000, 0x4202_680A);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2000_0000, 100, 2, 0, 0);
        sys
    };
    check(make, 120);
    let mut probe = make();
    probe.run_until(Tick(probe.current_tick.0 + 400));
    assert!(probe.code_cache_flushes() > 0, "dirty code must be flushed");
    assert!(
        probe.poll_ff_ticks() > 0,
        "fast-forward must run before the flush"
    );
}

#[test]
fn poll_ff_inline_dma_nonlocal_escape_replays_event_tick() {
    let make = || {
        let mut sys = dma_pio_poll(3, false, false);
        dma_channel(
            &mut sys,
            0,
            0x2001_0000,
            0x4003_4000,
            100_000,
            2,
            0x3f,
            1 << 4,
        );
        sys
    };
    check(make, 200);
    let mut probe = make();
    probe.run_until(Tick(probe.current_tick.0 + 2_000));
    assert!(
        probe.batch_exits() > 0,
        "nonlocal DMA must escape the batch"
    );
}

/// DMA completion with an enabled IRQ: the fast-forward stops before the
/// transfer, the ordinary loop replays the tick and a handler runs.
#[test]
fn poll_ff_inline_dma_irq_escape_and_handler() {
    // ldr r0,[pc,#4] -> DMA INTR; movs r1,#1; str r1,[r0] (W1C); bx lr
    const HANDLER: [u16; 6] = [0x4801, 0x2101, 0x6001, 0x4770, 0x0400, 0x5000];
    let waiter = [0xBF20u16, 0x3401, 0xE7FC]; // wfe; adds r4,#1; b <wfe>
    let make = || {
        let mut sys = dual(&FSTAT_WORD, &waiter, |s| {
            for &(reg, value) in &FSTAT_WORD_REGS {
                s.core0.cpu.r[reg] = value;
            }
            s.core1.scs.nvic.write_reg(0xE000_E100, 1 << 11); // DMA_IRQ_0
        });
        pio_program(&mut sys, 0, &SLOW_PULL, 1);
        load(&HANDLER, 0x2000_0200, &mut sys);
        sys.bus
            .sram_mut()
            .load(0x2000_106C, &0x2000_0201u32.to_le_bytes());
        sys.bus.sram_mut().write32(0x2001_0000, 0x1234_5678);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2002_0000, 1, 2, 0x3f, 0);
        sys.dma.write_reg(0x404, 1, WriteKind::Normal);
        sys
    };
    check(make, 40);
    let mut probe = make();
    probe.run_until(Tick(probe.current_tick.0 + 400));
    assert!(probe.core1.cpu.r[4] > 0, "core 1 must take the DMA IRQ");
    assert_eq!(probe.bus.sram().read32(0x2002_0000), Some(0x1234_5678));
}

#[test]
fn poll_ff_inline_dma_stop_at_window_end() {
    // RP2040 §§2.5, 3.2. Delayed DMA beats must remain ordered with PIO across a window boundary.
    let make = || dma_pio_poll(1, false, false);
    for end in [64, 65, 127, 128, 129, 255, 256, 257, 511, 512, 513] {
        let mut reference = make();
        while reference.current_tick.0 < end && !reference.is_halted() {
            reference.step_one();
        }
        let mut candidate = make();
        candidate.run_until(Tick(end));
        assert_same(&reference, &candidate, &format!("window end {end}"));
    }
}

#[test]
fn poll_ff_dma_pio_uart_firmware_matches_step_one_and_skips() {
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "dma_pio_uart")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("dma_pio_uart: toolchain unavailable");
        return;
    };
    compare(
        elf_system(&elf),
        elf_system(&elf),
        &[1_000, 10_000, 50_000, 200_000],
    );
    let mut probe = elf_system(&elf);
    for _ in 0..1_000 {
        probe.step_one();
    }
    let warm = probe.poll_ff_ticks();
    probe.run_until(Tick(201_000));
    let skipped = probe.poll_ff_ticks() - warm;
    assert!(
        skipped > 100_000,
        "dma_pio_uart must fast-forward: {skipped} of 200_000"
    );
}

/// The poll loop GCC emits for `dma_pio_uart`: the status address comes from
/// a PC-relative literal load *inside* the loop (ordinary memory), followed
/// by the pollable FSTAT read. The literal is a second, non-pollable read in
/// the proven lap. `ldr_hw` is `0x4904` (`ldr r1, [pc, #16]`, literal at
/// 0x2000_0014) or `0x49FF` (`ldr r1, [pc, #1020]`, literal at 0x2000_0400).
fn literal_poll(ldr_hw: u16, literal_at: u32, clkdiv: u32) -> Rp2040System {
    let code = [
        ldr_hw, // ldr r1, [pc, #...]
        0x6808, // ldr r0, [r1] (pollable FSTAT read)
        0x2180, // movs r1, #128
        0x0249, // lsls r1, r1, #9 (mask = TXFULL_SM0)
        0x4208, // tst r0, r1
        0xD1F9, // bne.n 0x00
        0x6023, // str r3, [r4]
        0x3301, // adds r3, #1
        0xE7F6, // b 0x00
    ];
    let mut sys = poll_loop(
        &code,
        &[(0, 0), (1, FSTAT_TXFULL), (3, 0), (4, TXF0)],
        &SLOW_PULL,
        clkdiv,
    );
    sys.core0.cpu.r[0] = sys.periph.pio0.poll_peek(0x004).unwrap();
    sys.bus.sram_mut().write32(literal_at, FSTAT);
    sys
}

#[test]
fn poll_ff_pc_relative_literal_matches_step_one_and_skips() {
    let make = || literal_poll(0x4904, 0x2000_0014, 3);
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(
        probe.poll_ff_ticks() > 10_000,
        "literal-poll lap must fast-forward: {}",
        probe.poll_ff_ticks()
    );
    assert!(probe.core0.cpu.r[3] > 0, "loop never pushed a word");
}

#[test]
fn poll_ff_pc_relative_literal_matches_step_one_with_dma() {
    let make = || {
        let mut sys = literal_poll(0x4904, 0x2000_0014, 3);
        dma_channel(&mut sys, 0, 0x2002_0000, 0x2003_0000, 100_000, 2, 0x3f, 0);
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(
        probe.poll_ff_ticks() > 10_000,
        "literal-poll lap with inline DMA must fast-forward: {}",
        probe.poll_ff_ticks()
    );
}

/// A DMA transfer overwrites the literal word the lap reads (with an alias
/// of the same FSTAT register, so the poll loop keeps its fixed point). The
/// fast-forward must notice the changed memory word, stop at the tick after
/// the transfer, and let the real loop execute the next literal load with the
/// new value.
#[test]
fn poll_ff_dma_overwrites_literal_word_matches_step_one() {
    const LITERAL: u32 = 0x2000_0400;
    const FSTAT_ALIAS: u32 = 0x5020_1004;
    let make = || {
        // 0x49FF: `ldr r1, [pc, #1020]` reaches 0x2000_0400, outside the
        // code line, so the DMA write does not dirty the decode cache.
        let mut sys = literal_poll(0x49FF, LITERAL, 3);
        sys.bus.sram_mut().write32(0x2001_0000, FSTAT_ALIAS);
        dma_channel(&mut sys, 0, 0x2001_0000, LITERAL, 1, 2, 0x3f, 0);
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 1_000));
    assert_eq!(
        probe.bus.sram().read32(LITERAL),
        Some(FSTAT_ALIAS),
        "DMA must overwrite the literal word"
    );
    assert!(
        probe.poll_ff_ticks() > 0,
        "fast-forward must run before the literal changes"
    );
}

/// DMA overwrites the literal word of the lap where it shares a cached code
/// line with the loop: one transfer both changes a recorded memory read and
/// dirties decoded code. The fast-forward must stop and leave the window so
/// the decode cache is flushed before the next fetch.
#[test]
fn poll_ff_dma_overwrites_literal_in_code_line_matches_step_one() {
    const LITERAL: u32 = 0x2000_0014;
    const FSTAT_ALIAS: u32 = 0x5020_1004;
    let make = || {
        let mut sys = literal_poll(0x4904, LITERAL, 3);
        sys.bus.sram_mut().write32(0x2001_0000, FSTAT_ALIAS);
        // Pace the single transfer by PIO1 SM0's TX FIFO (DREQ_PIO1_TX0):
        // the FIFO is kept full until PIO1's second pull, about 32 * 20
        // ticks later (around tick 700), so the transfer lands while the
        // fast-forward runs. PIO1 does not change the polled PIO0 FSTAT.
        pio_program(&mut sys, 1, &SLOW_PULL, 20);
        while !sys.periph.pio1.fifo[0].tx_full() {
            sys.periph.pio1.fifo[0].tx_push(0);
        }
        // Let SM0 take its first word, then refill the FIFO.
        while sys.periph.pio1.fifo[0].tx_full() {
            sys.step_one();
        }
        while !sys.periph.pio1.fifo[0].tx_full() {
            sys.periph.pio1.fifo[0].tx_push(0);
        }
        dma_channel(&mut sys, 0, 0x2001_0000, LITERAL, 1, 2, 8, 0);
        sys
    };
    check(make, 300);
    compare_every_tick(make, 600);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 1_000));
    assert_eq!(probe.bus.sram().read32(LITERAL), Some(FSTAT_ALIAS));
    assert!(
        probe.code_cache_flushes() > 0,
        "the DMA write must flush code"
    );
}

/// One candidate advanced through many bounded windows reuses its proven
/// lap. In debug builds `lap_for_attempt` re-proves on every reuse and asserts
/// the lap is identical, so this covers the cache over 50k ticks; the dense
/// pass covers each tick boundary of the first 600 ticks.
#[test]
fn poll_lap_cache_reuse_matches_step_one() {
    let make = || literal_poll(0x49FF, 0x2000_0400, 3);
    compare_every_tick(make, 600);
    let mut reference = make();
    let mut candidate = make();
    for &target in &[10_000, 20_000, 50_000] {
        while reference.current_tick.0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(&reference, &candidate, &format!("cache reuse {target}"));
    }
    assert!(
        candidate.poll_lap_cache_hits() > 0,
        "polling lap cache must be reused across windows"
    );
    assert!(
        candidate.poll_ff_ticks() > 25_000,
        "cache reuse must keep fast-forwarding: {}",
        candidate.poll_ff_ticks()
    );
}

/// A debug write overwrites an instruction of the polled loop between two
/// fast-forwards. It invalidates the decode cache and clears the lap cache,
/// so the next attempt must prove the new lap rather than reuse the old one.
#[test]
fn poll_lap_cache_cleared_by_code_overwrite_matches_step_one() {
    const CODE: u32 = 0x2000_0000;
    let make = || literal_poll(0x49FF, 0x2000_0400, 3);
    let mut reference = make();
    let mut candidate = make();
    while reference.current_tick.0 < 2_000 {
        reference.step_one();
    }
    candidate.run_until(Tick(2_000));
    assert_same(&reference, &candidate, "before code overwrite");
    assert!(candidate.poll_lap_cache_hits() > 0);
    // `nop; ldr r0, [r1]`: the literal load is gone, r1 keeps FSTAT, so the
    // loop still polls but with a different lap period.
    let words = 0x6808_BF00u32.to_le_bytes();
    DebugTarget::write_memory(&mut reference, CODE, &words);
    DebugTarget::write_memory(&mut candidate, CODE, &words);
    for &target in &[4_000, 8_000, 16_000] {
        while reference.current_tick.0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(
            &reference,
            &candidate,
            &format!("after code overwrite {target}"),
        );
    }
}

/// A proven lap reads a flag word into `r2`, tests it against the pollable
/// FSTAT value, then clears `r2` before returning to the lap entry. The flag
/// value is therefore absent from the lap entry CPU state (and from
/// `pre_read`), so only the recorded-memory-value check can detect a change.
fn flag_poll(flag: u32) -> Rp2040System {
    const CODE: [u16; 8] = [
        0x6808, // ldr r0, [r1]  (pollable FSTAT read; poll_hint fires here)
        0x682A, // ldr r2, [r5]  (flag word in ordinary memory)
        0x4210, // tst r0, r2
        0x461A, // mov r2, r3    (r3 = 0; no flag clobber)
        0xD1FA, // bne.n 0x00    (spin while the flag bit is set)
        0x6023, // str r3, [r4]
        0x3301, // adds r3, #1
        0xE7F7, // b 0x00
    ];
    let mut sys = poll_loop(
        &CODE,
        &[(1, FSTAT), (3, 0), (4, TXF0), (5, 0x2000_0400)],
        &SLOW_PULL,
        3,
    );
    sys.bus.sram_mut().write32(0x2000_0400, flag);
    sys
}

#[test]
fn poll_lap_cache_rejects_changed_memory_word_matches_step_one() {
    const FLAG: u32 = 0x2000_0400;
    let make = || flag_poll(1 << 24);
    let mut reference = make();
    let mut candidate = make();
    while reference.current_tick.0 < 2_000 {
        reference.step_one();
    }
    candidate.run_until(Tick(2_000));
    assert_same(&reference, &candidate, "before flag change");
    assert!(candidate.poll_lap_cache_hits() > 0);
    // Bit 0 is clear in FSTAT: the real loop now falls out of the spin and
    // increments `r3`, but a stale lap would keep skipping spin laps.
    for sys in [&mut reference, &mut candidate] {
        sys.bus.sram_mut().write32(FLAG, 1);
        // A write to a data word outside any fetched code line does not
        // dirty code; discard the host-write marker so the next window keeps
        // its decoded instructions and its proven lap.
        sys.bus.take_code_dirty();
    }
    for &target in &[4_000, 8_000, 16_000] {
        while reference.current_tick.0 < target && !reference.is_halted() {
            reference.step_one();
        }
        candidate.run_until(Tick(target));
        assert_same(
            &reference,
            &candidate,
            &format!("after flag change {target}"),
        );
    }
}

#[test]
fn poll_ff_windows_end_between_reads() {
    let make = || poll_loop(&FSTAT_WORD, &FSTAT_WORD_REGS, &SLOW_PULL, 1);
    compare_every_tick(make, 200);
    compare(
        make(),
        make(),
        &[5_000, 5_001, 5_002, 5_003, 5_033, 5_034, 9_999, 10_000],
    );
}

/// A firmware with inline PIO but no pollable status read never arms the
/// fast-forward; every window uses the unarmed instantiation.
#[test]
fn poll_ff_unarmed_without_pollable_read() {
    let mut probe = toggling_pio();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert_eq!(probe.poll_ff_ticks(), 0);
}

const GPIO_IN: u32 = 0xD000_0004;
/// `ldr r2,[r1]; tst r2,r0; beq <ldr>; str r3,[r4]; adds r3,#1; b <ldr>`: count the laps that see
/// the pin high in memory.
const GPIO_IN_POLL: [u16; 6] = [0x680A, 0x4202, 0xD0FC, 0x6023, 0x3301, 0xE7F9];
const GPIO_IN_POLL_BYTE: [u16; 6] = [0x780A, 0x4202, 0xD0FC, 0x6023, 0x3301, 0xE7F9];
/// As `examples/press`: `ldr r2,[r1]; tst r2,r0; bne <ldr>; b <ldr>`.
const GPIO_IN_IDLE: [u16; 4] = [0x680A, 0x4202, 0xD1FC, 0xE7FB];

fn gpio_poll(code: &[u16], mask: u32) -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    for (reg, value) in [(0, mask), (1, GPIO_IN), (3, 0), (4, 0x2001_0000)] {
        sys.core0.cpu.r[reg] = value;
    }
    sys
}

/// Input changes between windows, at every distance up to a few laps, so that the first reads
/// fall into the two ticks of the input synchroniser.
#[test]
fn poll_ff_gpio_in_external_input_matches_step_one_and_skips() {
    for (name, code) in [("word", GPIO_IN_POLL), ("byte", GPIO_IN_POLL_BYTE)] {
        let (mut reference, mut candidate) = (gpio_poll(&code, 4), gpio_poll(&code, 4));
        for (i, high) in [false, true, false, true, true, false]
            .into_iter()
            .cycle()
            .take(60)
            .enumerate()
        {
            for sys in [&mut reference, &mut candidate] {
                sys.set_gpio_drive(4, if high { 4 } else { 0 });
            }
            let until = candidate.current_tick.0
                + 1
                + (i as u64 * 7) % 23
                + if i % 5 == 0 { 400 } else { 0 };
            while reference.current_tick.0 < until {
                reference.step_one();
            }
            candidate.run_until(Tick(until));
            assert_same(&reference, &candidate, &format!("{name} {i}"));
        }
        assert!(
            candidate.core0.cpu.r[3] > 0,
            "{name}: the pin was never seen high"
        );
        assert!(
            candidate.poll_ff_ticks() > 1000,
            "{name}: {}",
            candidate.poll_ff_ticks()
        );
    }
}

/// PIO drives the pin that the CPU polls.
#[test]
fn poll_ff_gpio_in_driven_by_pio_matches_step_one_and_skips() {
    for divider in [1, 3, 50] {
        let make = || {
            let mut sys = gpio_poll(&GPIO_IN_POLL, 1);
            sys.periph.io_bank0.write(0x4001_4004, 6);
            // set pins,1 [31]; nop [31]; set pins,0 [31]; nop [31]
            pio_program(&mut sys, 0, &[0xFF01, 0xBF42, 0xFF00, 0xBF42], divider);
            sys
        };
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(probe.current_tick.0 + 20_000));
        assert!(
            probe.core0.cpu.r[3] > 0,
            "div {divider}: the pin was never seen high"
        );
        assert!(
            probe.poll_ff_ticks() > 1000,
            "div {divider}: {}",
            probe.poll_ff_ticks()
        );
    }
}

/// Waiting for a button must cost next to nothing.
#[test]
fn gpio_in_poll_skips_almost_all_ticks() {
    let mut probe = gpio_poll(&GPIO_IN_IDLE, 4);
    // The first window finds out that the firmware polls.
    probe.run_until(Tick(probe.current_tick.0 + 100));
    let start = probe.current_tick.0;
    let exits = probe.batch_exits();
    probe.run_until(Tick(start + 1_000_000));
    assert!(probe.poll_ff_ticks() > 990_000, "{}", probe.poll_ff_ticks());
    assert!(probe.batch_exits() - exits < 10);
}

const FIFO_ST: u32 = 0xD000_0050;
const FIFO_RD: u32 = 0xD000_0058;

/// `ldr r2,[r1]; tst r2,r0; beq <ldr>; b <ldr>`: spin while the masked
/// FIFO_ST bits are clear, then keep spinning. Both laps are fixed points.
const FIFO_ST_POLL: [u16; 4] = [0x680A, 0x4202, 0xD0FC, 0xE7FB];
const FIFO_ST_POLL_BYTE: [u16; 4] = [0x780A, 0x4202, 0xD0FC, 0xE7FB];
const FIFO_ST_POLL_HALF: [u16; 4] = [0x880A, 0x4202, 0xD0FC, 0xE7FB];

/// `str r3,[r2]` (clear WOF/ROE), then poll: all branch offsets target
/// the `ldr r5,[r2]` at index 1.
const CLEAR_WOF_THEN_POLL: [u16; 5] = [0x6013, 0x6815, 0x4225, 0xD0FC, 0xE7FB];

fn fifo_st_single(code: &[u16], regs: &[(usize, u32)]) -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    for &(reg, value) in regs {
        sys.core0.cpu.r[reg] = value;
    }
    sys
}

fn assert_fifo_st_fast_forwarded(probe: &Rp2040System, start: u64, name: &str) {
    let skipped = probe.poll_ff_ticks() - start;
    assert!(
        skipped > 10_000,
        "{name}: FIFO_ST poll must fast-forward: {skipped}"
    );
}

/// Core 1 launched and asleep in WFE, core 0's TX FIFO full: core 0 spins on
/// FIFO_ST.RDY with word, halfword and byte reads.
#[test]
fn poll_ff_fifo_st_rdy_full_matches_step_one_and_skips() {
    for (name, code, addr) in [
        ("word", &FIFO_ST_POLL[..], FIFO_ST),
        ("half", &FIFO_ST_POLL_HALF[..], FIFO_ST),
        ("byte", &FIFO_ST_POLL_BYTE[..], FIFO_ST),
        ("byte_lane_1", &FIFO_ST_POLL_BYTE[..], FIFO_ST + 1),
        ("half_lane_1", &FIFO_ST_POLL_HALF[..], FIFO_ST + 2),
    ] {
        let make = || {
            let mut sys = dual(code, &[0xBF20, 0xE7FE], |_| {});
            sys.core0.cpu.r[0] = 2;
            sys.core0.cpu.r[1] = addr;
            for value in 0..8 {
                sys.periph.sio.fifo.push_rx(1, value);
            }
            sys
        };
        check(make, 300);
        let mut probe = make();
        let start = probe.current_tick.0;
        probe.run_until(Tick(start + 20_000));
        assert!(
            probe.core1.is_wfe_sleeping(),
            "{name}: core 1 must stay asleep"
        );
        assert_eq!(probe.periph.sio.debug_read(0, 0x050) & 2, 0, "{name}");
        assert_fifo_st_fast_forwarded(&probe, 0, name);
    }
}

/// Core 1 asleep, core 0's RX FIFO non-empty: poll FIFO_ST.VLD instead.
#[test]
fn poll_ff_fifo_st_vld_matches_step_one_and_skips() {
    let make = || {
        let mut sys = dual(&FIFO_ST_POLL, &[0xBF20, 0xE7FE], |_| {});
        sys.core0.cpu.r[0] = 1;
        sys.core0.cpu.r[1] = FIFO_ST;
        for value in 0..8 {
            sys.periph.sio.fifo.push_rx(0, value);
        }
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(probe.core1.is_wfe_sleeping());
    assert_eq!(probe.periph.sio.debug_read(0, 0x050) & 1, 1);
    assert_fifo_st_fast_forwarded(&probe, 0, "vld");
}

/// With core 1 awake and alternately popping and pushing the FIFO, core 0's
/// FIFO_ST reads stay in the dual-core lockstep loop: no fast-forward, but
/// still exact.
#[test]
fn poll_ff_fifo_st_awake_core1_matches_step_one() {
    // ldr r3,[r0,#0x58] (pop); str r1,[r0,#0x54] (push); adds r1,#1;
    // nop x10; b <pop>
    let pop_push: Vec<u16> = [0x6D83u16, 0x6541, 0x3101]
        .into_iter()
        .chain([0xBF00; 10])
        .chain([0xE7F1])
        .collect();
    let make = || {
        let mut sys = dual(&FIFO_ST_POLL, &pop_push, |s| {
            s.core0.cpu.r[0] = 1;
            s.core0.cpu.r[1] = FIFO_ST;
            s.core1.cpu.r[0] = 0xD000_0000;
            s.core1.cpu.r[1] = 0x1234_5678;
        });
        for value in 0..8 {
            sys.periph.sio.fifo.push_rx(1, value);
        }
        sys
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(probe.core1.cpu.r[1] > 0x1234_5678, "core 1 kept pushing");
    assert_eq!(
        probe.poll_ff_ticks(),
        0,
        "dual core must never fast-forward"
    );
}

/// Core 0 overflows its TX FIFO and underflows its RX FIFO, clears both
/// sticky flags with a FIFO_ST write, then polls the stable status word.
#[test]
fn poll_ff_fifo_st_wof_roe_clear_matches_step_one_and_skips() {
    let make = || {
        let mut sys = fifo_st_single(&CLEAR_WOF_THEN_POLL, &[(2, FIFO_ST), (3, 0xC), (4, 2)]);
        sys.periph.sio.fifo.drain_rx(0); // The read below must underflow.
        for _ in 0..9 {
            sys.periph.sio.write(0, 0x054, 0); // 9th push sets WOF
        }
        sys.periph.sio.read(0, FIFO_RD - 0xD000_0000); // empty pop sets ROE
        sys.periph.sio.fifo.drain_rx(1); // RDY is set again
        sys
    };
    check(make, 300);
    let mut probe = make();
    assert_eq!(probe.periph.sio.debug_read(0, 0x050) & 0xC, 0xC);
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert_eq!(probe.periph.sio.debug_read(0, 0x050) & 0xC, 0);
    assert_fifo_st_fast_forwarded(&probe, 0, "wof_roe");
}

/// The real dual-core firmware: core 0's `multicore_fifo_push_blocking`
/// spins on FIFO_ST.RDY while core 1 sleeps in WFE until a timer IRQ.
#[test]
fn poll_ff_fifo_wait_firmware_matches_step_one_and_skips() {
    let Some(elf) =
        mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "dualcore_fifo_wait")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip(
            "dualcore_fifo_wait: toolchain unavailable",
        );
        return;
    };
    check(|| elf_system(&elf), 400);
    compare(
        elf_system(&elf),
        elf_system(&elf),
        &[1_000, 10_000, 50_000, 100_000, 200_000],
    );
    let mut probe = elf_system(&elf);
    probe.run_until(Tick(10_000)); // warmup: let core 1 launch and sleep
    let warm = probe.poll_ff_ticks();
    probe.run_until(Tick(210_000));
    let skipped = probe.poll_ff_ticks() - warm;
    assert!(
        skipped > 100_000,
        "firmware FIFO_ST poll must fast-forward: {skipped} of 200_000"
    );
}

fn pio_cpu_access(code: &[u16], address: u32, routed: bool, sm_enabled: bool) -> Rp2040System {
    let mut sys = if sm_enabled {
        pio_with_code(code)
    } else {
        settled(parked_loop())
    };
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[0] = 0x55;
    sys.core0.cpu.r[1] = address;
    if routed {
        // SM IRQ routing is enabled but no SM IRQ flag is asserted.
        sys.periph
            .pio0
            .write_reg(0x12c, 1 << 8, WriteKind::Normal, sys.current_tick);
    }
    sys
}

#[test]
fn pio_local_accesses_and_barriers() {
    // Repeated LDR/STR, then branch back. Test both inline PIO and CPU-only windows.
    for (code, address, routed, sm_enabled, should_break) in [
        (&[0x6808u16, 0xE7FD][..], 0x5020_0004, false, true, false), // FSTAT
        (&[0x6808, 0xE7FD], 0x5020_000c, false, true, false),        // FLEVEL
        (&[0x6808, 0xE7FD], 0x5020_0008, false, true, false),        // FDEBUG
        (&[0x6808, 0xE7FD], 0x5020_0020, false, true, false),        // RXUNDER
        (&[0x6008, 0xE7FD], 0x5020_0010, false, true, false),        // TXF
        (&[0x7008, 0xE7FD], 0x5020_0010, false, true, false),        // STRB TXF
        (&[0x8008, 0xE7FD], 0x5020_0010, false, true, false),        // STRH TXF
        (&[0x6008, 0xE7FD], 0x5020_1010, false, true, false),        // XOR alias TXF
        (&[0x6008, 0xE7FD], 0x5020_2010, false, true, false),        // SET alias TXF
        (&[0x6008, 0xE7FD], 0x5020_3010, false, true, false),        // CLR alias TXF
        (&[0x6808, 0xE7FD], 0x5020_0004, false, false, false),       // CPU-only FSTAT
        (&[0x6008, 0xE7FD], 0x5020_0010, false, false, false),       // CPU-only TXF
        (&[0x6808, 0xE7FD], 0x5020_0020, true, false, true),         // routed RXF
        (&[0x6008, 0xE7FD], 0x5020_0010, true, false, true),         // routed TXF
        (&[0x6008, 0xE7FD], 0x5020_0000, false, false, true),        // CTRL
        (&[0x6008, 0xE7FD], 0x5020_00d8, false, false, true),        // SM_INSTR
        (&[0x6008, 0xE7FD], 0x5020_00c8, false, false, true),        // CLKDIV
        (&[0x6008, 0xE7FD], 0x5020_0030, false, false, true),        // IRQ
    ] {
        let make = || pio_cpu_access(code, address, routed, sm_enabled);
        compare_every_tick(make, 80);
        let mut probe = make();
        probe.run_until(Tick(180));
        if should_break {
            assert!(probe.batch_exits() > 20, "{address:#x} must break");
        } else {
            assert!(
                probe.batch_exits() < 4,
                "{address:#x} must stay local: {}",
                probe.batch_exits()
            );
        }
    }
}

#[test]
fn pio_fifo_side_effects_match_each_tick() {
    // A blocked PUSH retries until the CPU's RXF pop frees a slot.
    let rx_release = || {
        let mut sys = pio_cpu_access(&[0x6808, 0xE7FD], 0x5020_0020, false, false);
        pio_program(&mut sys, 0, &[0x4001, 0x8020], 1); // IN pins,1; PUSH block
        for value in 0..4 {
            assert!(sys.periph.pio0.fifo[0].rx_push(value));
        }
        sys
    };
    compare_every_tick(rx_release, 120);

    // The fifth TXF push fails and sets FDEBUG.TXOVER; byte and halfword
    // stores are covered by pio_local_accesses_and_barriers.
    let tx_full = || {
        let mut sys = pio_cpu_access(&[0x6008, 0xE7FD], 0x5020_0010, false, false);
        for value in 0..4 {
            assert!(sys.periph.pio0.fifo[0].tx_push(value));
        }
        sys
    };
    compare_every_tick(tx_full, 120);
    let mut probe = tx_full();
    probe.run_until(Tick(120));
    assert_ne!(probe.periph.pio0.fdebug & (1 << 16), 0);

    // With routing enabled, compare the NVIC on the store's tick as well.
    let routed = || pio_cpu_access(&[0x6008, 0xE7FD], 0x5020_0010, true, false);
    compare_every_tick(routed, 120);
}

/// A new full decode on CPU1 must snapshot and execute exactly once.
#[test]
fn fused_dual_decode_miss_and_partial_writes() {
    for push in [false, true] {
        let make = || {
            let stores: Vec<u16> = [0x6013; 12].into_iter().chain([0xe7fe]).collect();
            dual(
                &stores,
                &[
                    0xbf00,
                    0xe000,
                    0xbf00,
                    if push { 0xb403 } else { 0xc403 },
                    0xe7fe,
                ],
                |s| {
                    s.core0.cpu.r[2] = 0x2001_0004;
                    s.core0.cpu.r[3] = 0xabcdef;
                    s.core1.cpu.r[4] = 0x2001_0000;
                    s.core1.cpu.sp_main = 0x2001_0008;
                    s.core1.cpu.r[0] = 0x1234;
                    s.core1.cpu.r[1] = 0x5678;
                },
            )
        };
        compare_every_tick(make, 30);
        let mut s = make();
        s.run_until(Tick(8));
        assert!(s.fused_dual_ticks() > 0);
        assert_eq!(s.bus.sram().read32(0x2001_0000), Some(0x1234));
        assert_eq!(s.core1.cpu.pc, CORE1_CODE + 6);
        assert_eq!(s.core1.cpu.sp_main, 0x2001_0008);
        assert_eq!(s.core1.cpu.r[4], 0x2001_0000);
    }
}

#[test]
fn fused_dual_compute_sleep_fault_and_return() {
    for sleeper in [None, Some(0), Some(1)] {
        let make = || {
            dual(
                &[0x3301, 0x6013, 0x6810, 0x4043, 0xe7fa],
                &[0x3301, 0x6013, 0x6810, 0x4043, 0xe7fa],
                |s| {
                    s.core0.cpu.r[2] = 0x2001_0000;
                    s.core1.cpu.r[2] = 0x2001_0004;
                    if sleeper == Some(0) {
                        s.core0.set_wfe_sleeping(true);
                    }
                    if sleeper == Some(1) {
                        s.core1.set_wfe_sleeping(true);
                    }
                },
            )
        };
        check(make, 30);
        let mut s = make();
        s.run_until(Tick(100));
        assert!(s.fused_ticks() + s.fused_dual_ticks() > 90);
    }
    for insn in [0xde00, 0x4770] {
        // undefined; bx lr (EXC_RETURN)
        let make = || {
            dual(&[0xe7fe], &[0xbf00, 0xbf00, insn, 0xe7fe], |s| {
                s.core1.cpu.lr = 0xffff_fff9;
                s.core1.cpu.sp_main = 0x2002_0000;
                s.core1.cpu.mode = mimop_rp2040::cpu::state::ExecMode::Handler;
                s.core1.cpu.ipsr = 16;
                s.core1.scs.nvic.set_active(0);
                let frame: [u32; 8] = [1, 2, 3, 4, 5, 6, CORE1_CODE + 6, 0x0100_0000];
                let bytes: Vec<u8> = frame.into_iter().flat_map(u32::to_le_bytes).collect();
                s.bus.sram_mut().load(0x2002_0000, &bytes);
            })
        };
        compare_every_tick(make, 8);
        let mut s = make();
        s.run_until(Tick(8));
        assert!(s.fused_dual_ticks() > 0);
        assert_eq!(s.is_halted(), insn == 0xde00);
    }
}

/// PPB accesses must use the issuing core's NVIC on every fused tick.
#[test]
fn fused_dual_ppb_access_binds_own_nvic() {
    for accessor in [Some(0), Some(1), None] {
        for nops in 0..4 {
            for write in [false, true] {
                let make = || {
                    // The first NOP settles the system before the timing sweep.
                    let mut code = vec![0xbf00; nops + 1];
                    code.extend([if write { 0x6008 } else { 0x680a }, 0xe7fe]);
                    let mut s = dual(
                        if accessor == Some(1) {
                            &[0xe7fe]
                        } else {
                            &code
                        },
                        if accessor == Some(0) {
                            &[0xe7fe]
                        } else {
                            &code
                        },
                        |s| {
                            s.core1.scs.nvic.write_reg(0xE000_ED08, 0x2000_1800);
                            for (i, core) in [&mut s.core0, &mut s.core1].into_iter().enumerate() {
                                core.cpu.r[0] = 1 << (i + 4);
                                core.cpu.r[1] = if write { 0xE000_E100 } else { 0xE000_ED08 };
                            }
                        },
                    );
                    s.step_one();
                    s
                };
                compare_every_tick(make, 10);
                let mut s = make();
                s.run_until(Tick(11));
                assert!(s.fused_dual_ticks() > 0);
            }
        }
    }
}

#[test]
fn fused_dual_icsr_reads_bind_own_ipsr() {
    let make = || {
        let mut s = dual(&[0x6808, 0x6010, 0xe7fc], &[0xe7fe], |s| {
            s.core0.cpu.r[1] = 0xE000_ED04;
            s.core0.cpu.r[2] = 0x2001_0000;
            s.core0.cpu.ipsr = 15;
            s.core0.cpu.mode = mimop_rp2040::cpu::state::ExecMode::Handler;
            s.core0
                .scs
                .scb
                .set_active(mimop_cortex_m::v6m::scs::Exception::SysTick);
        });
        s.step_one();
        s
    };
    compare_every_tick(make, 20);
    let mut s = make();
    s.run_until(Tick(21));
    assert!(s.fused_dual_ticks() > 0);
    assert_eq!(s.core0.cpu.r[0] & 0x3f, 15);
}

#[test]
fn branch_to_xn_system_region_matches_step_one() {
    let make = || {
        dual(&[0x4700], &[0xe7fe], |s| {
            s.core0.cpu.r[0] = 0xffff_fff9;
            s.bus
                .sram_mut()
                .load(0x2000_100c, &0x2000_0201u32.to_le_bytes());
            s.bus.sram_mut().load(0x2000_0200, &0xe7feu16.to_le_bytes());
        })
    };
    compare_every_tick(make, 8);
}

/// Like partial_stm_smc, but CPU0's store precedes its cached instruction.
/// CPU1's first STM word changes that instruction; the second word stalls.
#[test]
fn fused_dual_rollback_flushes_dirty_code() {
    for nops in 0..6 {
        let make = || {
            let mut code = vec![0xbf00; nops];
            code.extend([0xc022, 0xe7fe]);
            dual(&[0x6032, 0x3301, 0xe7fc], &code, |s| {
                s.core0.cpu.r[6] = 0x2000_2004;
                s.core1.cpu.r[0] = 0x2000_0000;
                s.core1.cpu.r[1] = 0x3401_6032;
                s.core1.cpu.r[5] = 0xe7fc;
            })
        };
        compare_every_tick(make, 20);
        let mut s = make();
        s.run_until(Tick(20));
        assert!(s.fused_dual_ticks() > 0);
        assert!(s.core0.cpu.r[4] > 0);
        if nops == 3 {
            assert!(s.bus.contention_count() > 0);
        }
    }
}

#[test]
fn fused_dual_core0_fault_halts() {
    let make = || dual(&[0xbf00, 0xbf00, 0xde00], &[0x3301, 0xe7fd], |_| {});
    compare_every_tick(make, 8);
    let mut reference = make();
    while reference.current_tick.0 < 8 && !reference.is_halted() {
        reference.step_one();
    }
    let mut s = make();
    s.run_until(Tick(8));
    assert!(s.fused_dual_ticks() > 0);
    assert!(s.is_halted());
    assert_same(&reference, &s, "CPU0 fault halting tick");
}

#[test]
fn fused_dual_cross_core_smc() {
    for writer in [0, 1] {
        let make = || {
            // Prime the victim's decode cache before the writer modifies it.
            let mut s = dual(&[0x2401, 0xe7fd], &[0x2401, 0xe7fd], |_| {});
            let (writer_pc, victim_pc) = if writer == 0 {
                (0x2000_0200, CORE1_CODE)
            } else {
                (0x2000_0200, 0x2000_0000)
            };
            load(&[0xbf00, 0x6013, 0xe7fe], writer_pc, &mut s);
            // Load all code before priming: host SRAM writes dirty both caches.
            s.step_one();
            let core = if writer == 0 {
                &mut s.core0
            } else {
                &mut s.core1
            };
            core.cpu.pc = writer_pc;
            core.cpu.r[2] = victim_pc;
            core.cpu.r[3] = 0xe7fd_2402;
            s
        };
        compare_every_tick(make, 12);
        if writer == 0 {
            let mut same_tick = make();
            same_tick.run_until(Tick(3));
            assert_eq!(
                same_tick.core1.cpu.r[4], 2,
                "CPU1 must see CPU0's write this tick"
            );
        }
        let mut s = make();
        s.run_until(Tick(12));
        assert!(s.fused_dual_ticks() > 0);
        assert_eq!(
            if writer == 0 {
                s.core1.cpu.r[4]
            } else {
                s.core0.cpu.r[4]
            },
            2
        );
    }
}

#[test]
fn fused_dual_firmware_path() {
    for name in [
        "dualcore_idle",
        "dualcore_contention",
        "dualcore_compute",
        "dualcore_pio",
    ] {
        let elf = if matches!(name, "dualcore_compute" | "dualcore_pio") {
            mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name)
        } else {
            mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name)
        };
        let Some(elf) = elf else { continue };
        if matches!(name, "dualcore_compute" | "dualcore_pio") {
            use object::{Object, ObjectSymbol};
            let file = object::File::parse(&*elf).unwrap();
            let result = file
                .symbols()
                .find(|sym| sym.name() == Ok("result"))
                .unwrap()
                .address() as u32;
            let mut probe = elf_system(&elf);
            let mut slept = false;
            for _ in 0..20_000 {
                probe.step_one();
                slept |= probe.core1.is_running() && probe.core0.is_wfe_sleeping();
            }
            assert!(slept, "core0 must wait for the producer");
            assert_ne!(probe.bus.sram().read32(result), Some(0));
            let first = probe.bus.sram().read32(result);
            probe.run_until(Tick(40_000));
            assert_ne!(
                probe.bus.sram().read32(result),
                first,
                "hash handshake must progress"
            );
        }
        let make = || {
            let mut s = elf_system(&elf);
            for _ in 0..2000 {
                s.step_one();
            }
            s
        };
        compare_every_tick(make, 30);
        let mut s = make();
        s.run_until(Tick(200_000));
        let before = s.fused_dual_ticks();
        s.run_until(Tick(300_000));
        let fused = s.fused_dual_ticks() - before;
        eprintln!("{name}: {fused}/100000 fused dual ticks");
        assert!(fused >= 90_000, "{name}: {fused}");
    }
}

#[test]
fn fused_dual_armed_timer_probes() {
    let make = || {
        dual(&[0xbf00, 0xbf40, 0xe7fc], &[0xe7fe], |s| {
            s.periph.timer.write(Tick(0), 0x10, 100);
        })
    };
    compare_every_tick(make, 20);
    let mut s = make();
    s.run_until(Tick(30));
    assert!(s.fused_dual_ticks() > 20);
}

#[test]
fn fused_dual_counts_exiting_tick_once() {
    let make = || dual(&[0xbf00, 0xbf40, 0xe7fe], &[0xe7fe], |_| {});
    let mut s = make();
    s.run_until(Tick(10));
    assert_eq!(s.fused_dual_ticks(), 9);
    assert_eq!(s.batched_ticks(), 9);
    assert_eq!(s.batch_exits(), 1);
    compare_every_tick(make, 10);
}

#[test]
fn fused_dual_wfe_and_same_tick_sev() {
    for sender in [0, 1] {
        let make = || {
            let signal = [0xbf00, 0xbf00, 0xbf40, 0xe7fb];
            let wait = [0xbf20, 0x3401, 0xe7fc];
            if sender == 0 {
                dual(&signal, &wait, |_| {})
            } else {
                dual(&wait, &signal, |_| {})
            }
        };
        compare_every_tick(make, 20);
        let mut s = make();
        s.run_until(Tick(20));
        assert!(s.fused_dual_ticks() > 10);
        assert!(
            if sender == 0 {
                s.core1.cpu.r[4]
            } else {
                s.core0.cpu.r[4]
            } > 0
        );
    }
}

fn dual_pio(core0: &[u16], core1: &[u16]) -> Rp2040System {
    let mut s = dual(core0, core1, |_| {});
    s.write_io_bank0(0x4001_4004, 6);
    pio_program(&mut s, 0, &[0xe001, 0xe000], 1);
    s
}

fn check_dual_pio(make: impl Fn() -> Rp2040System) {
    check(&make, 40);
    let mut s = make();
    let before = s.fused_ticks() + s.fused_dual_ticks();
    s.run_until(Tick(100));
    assert!(
        s.fused_ticks() + s.fused_dual_ticks() > before,
        "inline PIO must use a fused loop"
    );
}

#[test]
fn fused_dual_pio_toggle_and_sleep() {
    for fractional in [false, true] {
        for sleeper in [None, Some(0), Some(1)] {
            check_dual_pio(|| {
                let mut s = dual_pio(&[0xe7fe], &[0xe7fe]);
                if fractional {
                    s.periph.pio0.write_reg(
                        0x0c8,
                        (2 << 16) | (128 << 8),
                        WriteKind::Normal,
                        Tick(0),
                    );
                }
                if sleeper == Some(0) {
                    s.core0.set_wfe_sleeping(true);
                }
                if sleeper == Some(1) {
                    s.core1.set_wfe_sleeping(true);
                }
                s
            });
        }
    }
}

#[test]
fn fused_dual_pio_fifo_and_reads() {
    for core in [0, 1] {
        for (instruction, address) in [
            (0x6008, 0x5020_0010),
            (0x6808, 0x5020_0004),
            (0x6808, 0xd000_0004),
        ] {
            check_dual_pio(|| {
                let code = [0xbf00, instruction, 0xe7fc]; // NOP; access; B
                let mut s = if core == 0 {
                    dual_pio(&code, &[0xe7fe])
                } else {
                    dual_pio(&[0xe7fe], &code)
                };
                if instruction == 0x6008 {
                    pio_program(&mut s, 0, &[0x80a0, 0x6001], 1); // PULL block; OUT pins,1
                }
                let cpu = if core == 0 {
                    &mut s.core0.cpu
                } else {
                    &mut s.core1.cpu
                };
                cpu.r[0] = 1;
                cpu.r[1] = address;
                s
            });
        }
    }
}

#[test]
fn fused_dual_pio_sev_wfe() {
    for sender in [0, 1] {
        check_dual_pio(|| {
            let send = [0xbf00, 0xbf40, 0xe7fc]; // NOP; SEV; B
            let wait = [0xbf00, 0xbf20, 0xe7fc]; // NOP; WFE; B
            if sender == 0 {
                dual_pio(&send, &wait)
            } else {
                dual_pio(&wait, &send)
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Wake-ups and event ordering inside an armed skip
// ---------------------------------------------------------------------------

/// Core 1 sleeps in WFE when the fast-forward starts; a TIMER alarm IRQ on
/// core 1's NVIC wakes it in the middle of a skip and it then runs visible
/// work forever. Core 0 must stop skipping and step core 1 on every tick.
#[test]
fn poll_ff_core1_wakes_mid_skip_matches_step_one() {
    // core 1: wfe; adds r3,#1; str r3,[r5]; b <adds>
    let worker = [0xBF20u16, 0x3301, 0x602B, 0xE7FD];
    for us in [5, 9, 17, 33] {
        eprintln!("core 1 wakes at {us}us");
        let make = || {
            let mut sys = dual(&FSTAT_WORD, &worker, |s| {
                for &(reg, value) in &FSTAT_WORD_REGS {
                    s.core0.cpu.r[reg] = value;
                }
                s.core1.cpu.r[3] = 0;
                s.core1.cpu.r[5] = 0x2001_0004;
                s.core1.scs.nvic.write_reg(0xE000_E100, 1); // TIMER_IRQ_0 on core 1
            });
            pio_program(&mut sys, 0, &SLOW_PULL, 1);
            load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
            sys.bus
                .sram_mut()
                .load(0x2000_1040, &0x2000_0201u32.to_le_bytes());
            sys.periph.timer.write(Tick(0), 0x38, 1);
            let now_us = (sys.current_tick.0 / 125) as u32;
            sys.periph.timer.write(Tick(0), 0x10, now_us + us);
            sys
        };
        let mut probe = make();
        let alarm = probe.periph.timer.read(Tick(0), 0x10) as u64 * 125;
        probe.run_until(Tick(alarm - 50));
        assert!(probe.core1.is_wfe_sleeping(), "{us}us: core 1 still asleep");
        assert!(
            probe.poll_ff_ticks() > 0,
            "{us}us: skip must run before the wake: {}",
            probe.poll_ff_ticks()
        );
        compare_ticks(make, alarm - 60, alarm + 400);
        compare(make(), make(), &LADDER);
        let mut after = make();
        after.run_until(Tick(alarm + 400));
        assert!(after.core1.cpu.r[3] > 0, "{us}us: core 1 never ran");
        assert!(
            after.bus.sram().read32(0x2001_0000).unwrap() > 0,
            "{us}us: core 1 never took the timer IRQ"
        );
    }
}

/// Core 0 polls FIFO_ST.VLD with an empty RX FIFO; core 1 wakes from WFE on
/// a timer IRQ, executes `nops` instructions, pushes one FIFO word and then
/// works forever without sleeping. The push changes the polled value mid-skip
/// and core 1 stays awake afterwards.
fn fifo_st_core1_push(alarm_us: u32, nops: usize) -> Rp2040System {
    // wfe; nop xN; str r1,[r0,#0x54] (FIFO_WR); adds r3,#1; str r3,[r4]; b <adds>
    let mut core1 = vec![0xBF20u16];
    core1.extend((0..nops).map(|_| 0xBF00u16));
    core1.extend([0x6541, 0x3301, 0x6023, 0xE7FD]);
    let mut sys = dual(&FIFO_ST_POLL, &core1, |s| {
        s.core0.cpu.r[0] = 1; // FIFO_ST.VLD
        s.core0.cpu.r[1] = FIFO_ST;
        s.core1.cpu.r[0] = 0xD000_0000; // SIO
        s.core1.cpu.r[1] = 0x1234_5678;
        s.core1.cpu.r[3] = 0;
        s.core1.cpu.r[4] = 0x2001_0004;
        s.core1.scs.nvic.write_reg(0xE000_E100, 1); // TIMER_IRQ_0 on core 1
    });
    load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
    sys.bus
        .sram_mut()
        .load(0x2000_1040, &0x2000_0201u32.to_le_bytes());
    sys.periph.timer.write(Tick(0), 0x38, 1);
    let now_us = (sys.current_tick.0 / 125) as u32;
    sys.periph.timer.write(Tick(0), 0x10, now_us + alarm_us);
    sys
}

#[test]
fn poll_ff_fifo_st_core1_push_at_varied_tick_matches_step_one() {
    for (us, nops) in [(5, 0), (9, 3), (17, 7), (33, 0)] {
        eprintln!("FIFO push at {us}us after {nops} nops");
        let make = || fifo_st_core1_push(us, nops);
        let mut probe = make();
        let alarm = probe.periph.timer.read(Tick(0), 0x10) as u64 * 125;
        probe.run_until(Tick(alarm - 50));
        assert!(probe.core1.is_wfe_sleeping(), "{us}us: core 1 still asleep");
        assert!(
            probe.poll_ff_ticks() > 0,
            "{us}us: skip must run before the push: {}",
            probe.poll_ff_ticks()
        );
        compare_ticks(make, alarm - 60, alarm + 400);
        compare(make(), make(), &LADDER);
        let mut after = make();
        after.run_until(Tick(alarm + 400));
        assert!(after.core1.cpu.r[3] > 0, "{us}us: core 1 never ran");
        assert!(
            after.bus.sram().read32(0x2001_0000).unwrap() > 0,
            "{us}us: core 1 never took the timer IRQ"
        );
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(8))]
    #[test]
    fn poll_ff_fifo_st_core1_push_proptest_matches_step_one(us in 5u32..40, nops in 0usize..12) {
        let make = || fifo_st_core1_push(us, nops);
        let mut probe = make();
        let alarm = probe.periph.timer.read(Tick(0), 0x10) as u64 * 125;
        probe.run_until(Tick(alarm - 50));
        prop_assert!(probe.core1.is_wfe_sleeping(), "us {us}, nops {nops}");
        prop_assert!(probe.poll_ff_ticks() > 0, "us {us}, nops {nops}");
        compare_ticks(make, alarm - 30, alarm + 150);
        let mut after = make();
        after.run_until(Tick(alarm + 150));
        prop_assert!(after.core1.cpu.r[3] > 0, "us {us}, nops {nops}");
        prop_assert!(
            after.bus.sram().read32(0x2001_0000).unwrap() > 0,
            "us {us}, nops {nops}"
        );
    }
}

/// DMA completion with its IRQ enabled on `core0` or on a WFE-sleeping
/// `core1`. The completion escapes the fast-forward so the real loop can
/// process the last transfer and enter the handler on exactly that tick.
const DMA_IRQ_HANDLER: [u16; 12] = [
    0x4803, // ldr r0, [pc, #12] -> 0x5000_0400 (DMA INTR)
    0x2101, // movs r1, #1
    0x6001, // str r1, [r0]  (W1C)
    0x4803, // ldr r0, [pc, #12] -> 0x2003_0000 (IRQ counter)
    0x6802, // ldr r2, [r0]
    0x3201, // adds r2, #1
    0x6002, // str r2, [r0]
    0x4770, // bx lr
    0x0400, 0x5000, // 0x5000_0400
    0x0000, 0x2003, // 0x2003_0000
];

fn dma_irq_completion(clkdiv: u32, count: u32, irq_core1: bool) -> Rp2040System {
    // With a slow SM0 the whole PIO0 FSTAT word changes as TXF0 refills, so
    // poll PIO1's constant FSTAT instead; the transfer still escapes the
    // fast-forward when it completes.
    let pio1 = clkdiv == 3;
    let code: &[u16] = &FSTAT_WORD;
    let mask = if pio1 { 1 << 24 } else { 1 << 17 };
    let addr = if pio1 { 0x5030_0004 } else { FSTAT };
    let mut sys = if irq_core1 {
        // core 1: wfe; adds r4,#1; b <wfe>
        let waiter = [0xBF20u16, 0x3401, 0xE7FC];
        dual(code, &waiter, |s| {
            s.core0.cpu.r[0] = mask;
            s.core0.cpu.r[1] = addr;
            s.core0.cpu.r[3] = 0;
            s.core0.cpu.r[4] = if pio1 { 0x5030_0010 } else { 0x5020_0014 };
            s.core1.scs.nvic.write_reg(0xE000_E100, 1 << 11); // DMA_IRQ_0
        })
    } else {
        let mut sys = settled(parked_loop());
        load(code, 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.r[0] = mask;
        sys.core0.cpu.r[1] = addr;
        sys.core0.cpu.r[3] = 0;
        sys.core0.cpu.r[4] = 0x5020_0014; // TXF1
        sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
        sys.core0.scs.nvic.write_reg(0xE000_E100, 1 << 11); // DMA_IRQ_0
        sys
    };
    pio_program(&mut sys, 0, &FAST_PULL, clkdiv);
    for _ in 0..4 {
        sys.periph.pio0.fifo[1].tx_push(0xDEAD_BEEF);
    }
    for i in 0..16u32 {
        sys.bus
            .sram_mut()
            .write32(0x2001_0000 + i * 4, 0x1000_0000 + i);
    }
    // At clkdiv 1 an unpaced channel keeps the FIFO serviced on every tick;
    // at clkdiv 3 a paced channel only writes when SM0 has freed a slot.
    let dreq = if pio1 { 0 } else { 0x3f };
    dma_channel(&mut sys, 0, 0x2001_0000, TXF0, count, 2, dreq, 1 << 4);
    load(&DMA_IRQ_HANDLER, 0x2000_0200, &mut sys);
    sys.bus
        .sram_mut()
        .load(0x2000_106C, &0x2000_0201u32.to_le_bytes());
    sys.dma.write_reg(0x404, 1, WriteKind::Normal); // INTE0
    sys
}

#[test]
fn poll_ff_inline_dma_completion_irq_mid_skip_matches_step_one() {
    for (clkdiv, count, irq_core1) in [(1, 300, false), (3, 301, false), (1, 517, true)] {
        eprintln!("DMA completion div {clkdiv} count {count} core1 {irq_core1}");
        let make = || dma_irq_completion(clkdiv, count, irq_core1);
        let mut reference = make();
        let mut completion = 0;
        while !reference.is_halted() && reference.current_tick.0 < 20_000 {
            reference.step_one();
            if reference.bus.sram().read32(0x2003_0000).unwrap_or(0) > 0 {
                completion = reference.current_tick.0;
                break;
            }
        }
        assert!(
            completion > 100,
            "DMA completion IRQ never fired: tick {completion}"
        );
        let mut probe = make();
        probe.run_until(Tick(completion - 20));
        assert!(
            probe.poll_ff_ticks() > 0,
            "skip must run before completion: {}",
            probe.poll_ff_ticks()
        );
        compare_ticks(make, completion - 40, completion + 200);
        compare(make(), make(), &LADDER);
        let mut after = make();
        after.run_until(Tick(completion + 200));
        assert_eq!(
            after.bus.sram().read32(0x2003_0000),
            Some(1),
            "DMA completion must be handled exactly once"
        );
    }
}

/// `ldr r2,[r1] (status); tst r2,r0; beq <ldr>; b <ldr>`: both laps re-read the
/// pollable status word, so either value of the masked bit is a fixed point.
const STATUS_SPIN: [u16; 4] = [0x680A, 0x4202, 0xD0FC, 0xE7FB];

/// A DMA slot due at a window start must run before the next PIO step even
/// though the fast-forward's initial event cursor starts from PIO: the slot's
/// refill changes both the polled FSTAT bit and the TX FIFO contents.
fn tx_refill_poll(clkdiv: u32) -> Rp2040System {
    let mut sys = settled(parked_loop());
    pio_program(&mut sys, 0, &SLOW_PULL, clkdiv);
    load(&STATUS_SPIN, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[0] = 1 << 24; // FSTAT.TXEMPTY0
    sys.core0.cpu.r[1] = FSTAT;
    for i in 0..16u32 {
        sys.bus
            .sram_mut()
            .write32(0x2001_0000 + i * 4, 0x1000_0000 + i);
    }
    dma_channel(&mut sys, 0, 0x2001_0000, TXF0, 100_000, 2, 0, 1 << 4);
    sys
}

/// The same ordering with an RX FIFO DREQ: DMA drains RXF0 into SRAM while
/// SM0 pushes words, so a drain due at a window start must precede the push.
fn rx_drain_poll(clkdiv: u32) -> Rp2040System {
    let mut sys = settled(parked_loop());
    pio_program(&mut sys, 0, &[0x9F20], clkdiv); // PUSH block [31]
    load(&STATUS_SPIN, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[0] = 1 << 8; // FSTAT.RXEMPTY0
    sys.core0.cpu.r[1] = FSTAT;
    dma_channel(
        &mut sys,
        0,
        0x5020_0020, // RXF0
        0x2002_0000,
        100_000,
        2,
        4, // DREQ_PIO0_RX0
        1 << 5,
    );
    sys
}

#[test]
fn poll_ff_inline_dma_slot_before_slow_pio_step_matches_step_one() {
    for clkdiv in [4, 6, 8] {
        for kind in ["tx_refill", "rx_drain"] {
            eprintln!("DMA slot before PIO step: {kind} div {clkdiv}");
            let make = || {
                if kind == "tx_refill" {
                    tx_refill_poll(clkdiv)
                } else {
                    rx_drain_poll(clkdiv)
                }
            };
            check(make, 400);
            let mut probe = make();
            let start = probe.current_tick.0;
            probe.run_until(Tick(start + 20_000));
            assert!(
                probe.poll_ff_ticks() > 5_000,
                "{kind} div {clkdiv}: skip must run: {}",
                probe.poll_ff_ticks()
            );
        }
    }
}

// --- TIMER busy-wait loops ---

/// `busy_wait_us_32` shape:
/// `loop: ldr r3,[r2]; subs r3,r3,r1; cmp r3,r0; bls loop;`
/// `str r4,[r5]; adds r4,#1; ldr r1,[r2]; b loop`
const TIMER_BUSY_WAIT: [u16; 8] = [
    0x6813, // ldr r3, [r2]
    0x1A5B, // subs r3, r3, r1
    0x4283, // cmp r3, r0
    0xD9FB, // bls loop
    0x602C, // str r4, [r5]
    0x3401, // adds r4, #1
    0x6811, // ldr r1, [r2]
    0xE7F7, // b loop
];

/// Same loop but polling TIMERAWL with a byte load.
const TIMER_BUSY_WAIT_BYTE: [u16; 8] = [
    0x7813, // ldrb r3, [r2]
    0x1A5B, // subs r3, r3, r1
    0x4283, // cmp r3, r0
    0xD9FB, // bls loop
    0x602C, // str r4, [r5]
    0x3401, // adds r4, #1
    0x7811, // ldrb r1, [r2]
    0xE7F7, // b loop
];

/// Core 0 spins on `TIMELR`; core 1 spins on `TIMEHR`.
const TIMER_TIMELR_SPIN: [u16; 2] = [
    0x6820, // ldr r0, [r4]
    0xE7FD, // b loop
];
const TIMER_TIMEHR_SPIN: [u16; 2] = [
    0x6829, // ldr r1, [r5]
    0xE7FD, // b loop
];

/// 64-bit latched compare loop, target r3:r2, current r1:r0:
/// `loop: ldr r0,[r4] (TIMELR); ldr r1,[r5] (TIMEHR);`
/// `cmp r3,r1; bhi loop; bne done; cmp r2,r0; bhi loop;`
/// `done: str r6,[r7]; adds r6,#1; adds r2,#40; movs r0,#0;`
/// `adcs r3,r0; b loop`
const TIMER_LATCHED64: [u16; 13] = [
    0x6820, // ldr r0, [r4]  TIMELR (low, latches high)
    0x6829, // ldr r1, [r5]  TIMEHR (latched high)
    0x428B, // cmp r3, r1
    0xD8FB, // bhi loop
    0xD101, // bne done
    0x4282, // cmp r2, r0
    0xD8F8, // bhi loop
    0x603E, // done: str r6, [r7]
    0x3601, // adds r6, #1
    0x3228, // adds r2, #40
    0x2000, // movs r0, #0   (carry-preserving zero register)
    0x4143, // adcs r3, r0
    0xE7F2, // b loop
];

/// Same 64-bit latched loop, but TIMEHR is read before TIMELR so the high
/// word comes from the latch set by the previous lap.
const TIMER_LATCHED64_REVERSED: [u16; 13] = [
    0x6829, // ldr r1, [r5]  TIMEHR (previous lap's latch)
    0x6820, // ldr r0, [r4]  TIMELR (low, latches high)
    0x428B, // cmp r3, r1
    0xD8FB, // bhi loop
    0xD101, // bne done
    0x4282, // cmp r2, r0
    0xD8F8, // bhi loop
    0x603E, // done: str r6, [r7]
    0x3601, // adds r6, #1
    0x3228, // adds r2, #40
    0x2000, // movs r0, #0
    0x4143, // adcs r3, r0
    0xE7F2, // b loop
];

/// pico-sdk `busy_wait_until` shape on TIMERAWH/TIMERAWL:
/// `c: cmp r3,r1; bhi exit; bne reload; ldr r3,[r4] (TIMERAWL);`
/// `cmp r3,r0; bcc reload;`
/// `exit: str r6,[r5]; adds r6,#1; adds r0,#40; adcs r1,r1,r7;`
/// `ldr r3,[r2] (TIMERAWH); b c;`
/// `reload: ldr r3,[r2] (TIMERAWH); b c`
const TIMER_BUSY_WAIT_UNTIL: [u16; 14] = [
    0x428B, // c: cmp r3, r1
    0xD803, // bhi exit
    0xD108, // bne reload
    0x6823, // ldr r3, [r4]  TIMERAWL
    0x4283, // cmp r3, r0
    0xD305, // bcc reload
    0x602E, // exit: str r6, [r5]
    0x3601, // adds r6, #1
    0x3028, // adds r0, #40
    0x4179, // adcs r1, r1, r7 (r7 is zero)
    0x6813, // ldr r3, [r2]  TIMERAWH
    0xE7F3, // b c
    0x6813, // reload: ldr r3, [r2]  TIMERAWH
    0xE7F1, // b c
];

/// `busy_wait_us_32` with the TIMERAWL address loaded from an SRAM literal
/// each lap (`ldr r2,[pc,#16]` at the loop head).
const TIMER_BUSY_WAIT_LITERAL: [u16; 12] = [
    0x4A04, // ldr r2, [pc, #16] -> 0x4005_4028
    0x6813, // ldr r3, [r2]
    0x1A5B, // subs r3, r3, r1
    0x4283, // cmp r3, r0
    0xD9FA, // bls loop
    0x602C, // str r4, [r5]
    0x3401, // adds r4, #1
    0x6811, // ldr r1, [r2]
    0xE7F6, // b loop
    0xBF00, // nop (aligns the literal)
    0x4028, 0x4005, // 0x4005_4028
];

/// `loop: ldr r3,[r2] (TIMERAWL); str r3,[r5]; adds r4,#1; b loop` — a
/// store every lap means the lap is never fast-forwarded.
const TIMER_STORE_LOOP: [u16; 4] = [
    0x6813, // ldr r3, [r2]
    0x602B, // str r3, [r5]
    0x3401, // adds r4, #1
    0xE7FB, // b loop
];

/// Two TIMERAWL reads per lap, three `mov r8,r8` NOPs apart:
/// `loop: ldr r0,[r2]; mov r8,r8 x3; ldr r1,[r2]; cmp r1,r0;`
/// `bne done; b loop; done: str r4,[r5]; adds r4,#1; b loop`
const TIMER_TWO_READS: [u16; 12] = [
    0x6810, // ldr r0, [r2]
    0x46C0, // mov r8, r8 (nop-like)
    0x46C0, // mov r8, r8
    0x46C0, // mov r8, r8
    0x6811, // ldr r1, [r2]
    0x4281, // cmp r1, r0
    0xD101, // bne done
    0xE7F7, // b loop
    0x46C0, // nop (done is at 18)
    0x602C, // done: str r4, [r5]
    0x3401, // adds r4, #1
    0xE7F3, // b loop
];

/// The near-wrap preset applied by `TIMELW` then `TIMEHW`: the low word
/// wraps (and TIMEHR changes) at 40 us = 5000 ticks into the run.
const TIMER_NEAR_WRAP: u64 = 0x0000_0001_FFFF_FFD8;

/// Preset the free-running counter to `preset`, then set `r3:r2` to
/// `preset + 40 us` as the latched-loop target.
fn timer_preset(sys: &mut Rp2040System, preset: u64) {
    // Tick 0 has current_us == 0, so TIMELW sets the low word and the
    // following TIMEHW composes the full value from it.
    sys.periph.timer.write(Tick(0), 0x04, preset as u32);
    sys.periph.timer.write(Tick(0), 0x00, (preset >> 32) as u32);
}

fn timer_latched64(code: &[u16], near_wrap: bool) -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[4] = 0x4005_400C; // TIMELR
    sys.core0.cpu.r[5] = 0x4005_4008; // TIMEHR
    sys.core0.cpu.r[7] = 0x2000_0800; // counter
    sys.core0.cpu.r[6] = 0;
    if near_wrap {
        timer_preset(&mut sys, TIMER_NEAR_WRAP);
        let target = TIMER_NEAR_WRAP + 40;
        sys.core0.cpu.r[3] = (target >> 32) as u32;
        sys.core0.cpu.r[2] = target as u32;
    } else {
        sys.core0.cpu.r[3] = 0;
        sys.core0.cpu.r[2] = 40;
    }
    sys
}

fn timer_busy_wait_until(near_wrap: bool) -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(&TIMER_BUSY_WAIT_UNTIL, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[2] = 0x4005_4024; // TIMERAWH
    sys.core0.cpu.r[4] = 0x4005_4028; // TIMERAWL
    sys.core0.cpu.r[5] = 0x2000_0800; // counter
    sys.core0.cpu.r[6] = 0;
    sys.core0.cpu.r[7] = 0;
    if near_wrap {
        timer_preset(&mut sys, TIMER_NEAR_WRAP);
        let target = TIMER_NEAR_WRAP + 40;
        sys.core0.cpu.r[1] = (target >> 32) as u32; // hi_target
        sys.core0.cpu.r[0] = target as u32; // lo_target
        sys.core0.cpu.r[3] = (TIMER_NEAR_WRAP >> 32) as u32; // current hi
    } else {
        sys.core0.cpu.r[1] = 0; // hi_target
        sys.core0.cpu.r[0] = 40; // lo_target (40 us)
        sys.core0.cpu.r[3] = 0; // current hi
    }
    sys
}

fn timer_two_reads() -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(&TIMER_TWO_READS, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[2] = 0x4005_4028; // TIMERAWL
    sys.core0.cpu.r[5] = 0x2000_0800; // counter
    sys.core0.cpu.r[4] = 0;
    sys
}

/// Core 0 runs the 40 us `busy_wait_us_32` shape against `timer_addr`,
/// storing its wait counter at 0x2000_0800.
fn timer_busy_wait(code: &[u16], timer_addr: u32) -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    sys.core0.cpu.r[2] = timer_addr;
    sys.core0.cpu.r[0] = 40;
    sys.core0.cpu.r[1] = 0;
    sys.core0.cpu.r[5] = 0x2000_0800;
    sys.core0.cpu.r[4] = 0;
    sys
}

/// The loop must not end the CPU-only window on every TIMERAWL read: after
/// 40k ticks it stays fused and only the wait boundaries leave the window.
#[test]
fn timer_busy_wait_us32_matches_step_one() {
    let make = || timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
    check(make, 300);
    let mut probe = make();
    probe.run_until(Tick(40_000));
    assert!(
        probe.fused_ticks() > 30_000,
        "TIMERAWL busy-wait must stay fused: {}",
        probe.fused_ticks()
    );
    assert!(
        probe.batch_exits() < 200,
        "TIMERAWL busy-wait exits too often: {}",
        probe.batch_exits()
    );
    assert!(
        probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
        "busy-wait loop never completed a wait"
    );
    assert!(
        probe.poll_ff_ticks() > 25_000,
        "TIMERAWL busy-wait must be fast-forwarded: {}",
        probe.poll_ff_ticks()
    );
}

#[test]
fn timer_busy_wait_with_active_dma_matches_step_one() {
    let make = || {
        let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
        for i in 0..12_000 {
            sys.bus
                .sram_mut()
                .write32(0x2001_0000 + i * 4, i ^ 0x5a5a_1234);
        }
        dma_channel(
            &mut sys,
            0,
            0x2001_0000,
            0x2003_0000,
            12_000,
            2,
            0x3f,
            (1 << 4) | (1 << 5),
        );
        sys
    };
    check(make, 600);
    let mut probe = make();
    probe.run_until(Tick(2_000));
    assert!(probe.dma.has_active_channels());
    probe.run_until(Tick(40_000));
    assert!(probe.bus.sram().read32(0x2000_0800).unwrap() > 0);
}

#[test]
fn timer_busy_wait_with_short_dma_matches_step_one() {
    let make = || {
        let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
        for i in 0..256 {
            sys.bus
                .sram_mut()
                .write32(0x2001_0000 + i * 4, i ^ 0x1234_5678);
        }
        dma_channel(
            &mut sys,
            0,
            0x2001_0000,
            0x2002_0000,
            256,
            2,
            0x3f,
            (1 << 4) | (1 << 5),
        );
        sys
    };
    check(make, 600);
}

#[test]
fn timer_busy_wait_with_dma_writing_the_time_matches_step_one() {
    let make = || {
        let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
        for i in 0..2048 {
            sys.bus.sram_mut().write32(0x2001_0000 + i * 4, i * 7 + 3);
        }
        dma_channel(&mut sys, 0, 0x2001_0000, 0x4005_4000, 2048, 2, 0x3f, 1 << 4);
        sys
    };
    check(make, 600);
}

#[test]
fn timer_busy_wait_with_dma_writing_counter_matches_step_one() {
    let make = || {
        let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
        for i in 0..2048 {
            sys.bus.sram_mut().write32(0x2001_0000 + i * 4, i + 0x100);
        }
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2000_0800, 2048, 2, 0x3f, 1 << 4);
        sys
    };
    check(make, 600);
}

#[test]
fn timer_busy_wait_with_dma_writing_literal_matches_step_one() {
    let make = || {
        let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT_LITERAL, 0x4005_4028);
        for i in 0..2048 {
            let addr = if i & 1 == 0 { 0x4005_4028 } else { 0x4005_4024 };
            sys.bus.sram_mut().write32(0x2001_0000 + i * 4, addr);
        }
        dma_channel(&mut sys, 0, 0x2001_0000, 0x2000_0014, 2048, 2, 0x3f, 1 << 4);
        sys
    };
    check(make, 600);
}

#[test]
fn timer_busy_wait_us32_sweep_matches_step_one() {
    const WRAP_PRESET: u64 = 0x0000_0000_FFFF_FFF0;
    const TARGETS: [u64; 11] = [2, 7, 124, 125, 126, 249, 250, 5_200, 5_400, 10_400, 12_000];
    // The 125 start phases are independent; split them to keep this full
    // cross-product reasonably quick in debug builds.
    std::thread::scope(|scope| {
        for worker in 0..8 {
            scope.spawn(move || {
                for phase in (worker..125).step_by(8) {
                    for wait_us in [0, 1, 2, 40] {
                        for wrap in [false, true] {
                            let make = || {
                                let mut sys = settled(parked_loop());
                                for _ in 0..phase {
                                    sys.step_one();
                                }
                                load(&TIMER_BUSY_WAIT, 0x2000_0000, &mut sys);
                                sys.core0.cpu.pc = 0x2000_0000;
                                sys.core0.cpu.r[0] = wait_us;
                                sys.core0.cpu.r[2] = 0x4005_4028;
                                sys.core0.cpu.r[4] = 0;
                                sys.core0.cpu.r[5] = 0x2000_0800;
                                if wrap {
                                    let tick = sys.current_tick;
                                    sys.periph.timer.write(tick, 0x04, WRAP_PRESET as u32);
                                    sys.periph
                                        .timer
                                        .write(tick, 0x00, (WRAP_PRESET >> 32) as u32);
                                    assert_eq!(
                                        sys.periph.timer.read(tick, 0x28),
                                        WRAP_PRESET as u32
                                    );
                                    sys.core0.cpu.r[1] = WRAP_PRESET as u32;
                                } else {
                                    sys.core0.cpu.r[1] = 0;
                                }
                                sys
                            };
                            compare(make(), make(), &TARGETS);
                        }
                    }
                }
            });
        }
    });
}

#[test]
fn timer_busy_wait_us32_xor_alias_matches_step_one() {
    let make = || timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_5028);
    check(make, 300);
    let mut probe = make();
    probe.run_until(Tick(40_000));
    assert!(
        probe.poll_ff_ticks() > 25_000,
        "XOR-aliased TIMERAWL busy-wait must be fast-forwarded: {}",
        probe.poll_ff_ticks()
    );
}

#[test]
fn timer_latched64_matches_step_one_and_skips() {
    for near_wrap in [false, true] {
        eprintln!("timer_latched64 near_wrap={near_wrap}");
        let make = || timer_latched64(&TIMER_LATCHED64, near_wrap);
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(40_000));
        assert!(
            probe.poll_ff_ticks() > 0,
            "near_wrap={near_wrap}: latched 64-bit loop must be fast-forwarded: {}",
            probe.poll_ff_ticks()
        );
        assert!(
            probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
            "near_wrap={near_wrap}: latched loop never advanced its counter"
        );
    }
}

#[test]
fn timer_latched64_high_before_low_matches_step_one_and_skips() {
    for near_wrap in [false, true] {
        eprintln!("timer_latched64_reversed near_wrap={near_wrap}");
        let make = || timer_latched64(&TIMER_LATCHED64_REVERSED, near_wrap);
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(40_000));
        assert!(
            probe.poll_ff_ticks() > 0,
            "near_wrap={near_wrap}: TIMEHR-before-TIMELR loop must be fast-forwarded: {}",
            probe.poll_ff_ticks()
        );
        assert!(
            probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
            "near_wrap={near_wrap}: reversed latched loop never advanced its counter"
        );
    }
}

#[test]
fn timer_busy_wait_until_matches_step_one_and_skips() {
    for near_wrap in [false, true] {
        eprintln!("timer_busy_wait_until near_wrap={near_wrap}");
        let make = || timer_busy_wait_until(near_wrap);
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(40_000));
        assert!(
            probe.poll_ff_ticks() > 0,
            "near_wrap={near_wrap}: busy_wait_until loop must be fast-forwarded: {}",
            probe.poll_ff_ticks()
        );
        assert!(
            probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
            "near_wrap={near_wrap}: busy_wait_until never advanced its counter"
        );
    }
}

#[test]
fn timer_busy_wait_sram_literal_matches_step_one_and_skips() {
    let make = || timer_busy_wait(&TIMER_BUSY_WAIT_LITERAL, 0x4005_4028);
    check(make, 300);
    let mut probe = make();
    probe.run_until(Tick(40_000));
    assert!(
        probe.poll_ff_ticks() > 0,
        "SRAM-literal TIMERAWL busy-wait must be fast-forwarded: {}",
        probe.poll_ff_ticks()
    );
    assert!(
        probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
        "SRAM-literal busy-wait never completed a wait"
    );
}

/// `loop: ldr r3,[r2] (TIMERAWL); adds r4,#1; cmp r3,r0; bcc loop;`
/// `str r4,[r5]; adds r0,#40; b loop` — the lap count in r4 means no lap is
/// ever a fixed point.
const TIMER_COUNTING_LOOP: [u16; 7] = [
    0x6813, // 0x00 loop: ldr r3, [r2]
    0x3401, // 0x02 adds r4, #1
    0x4283, // 0x04 cmp r3, r0
    0xD3FB, // 0x06 bcc loop
    0x602C, // 0x08 str r4, [r5]
    0x3028, // 0x0A adds r0, #40
    0xE7F8, // 0x0C b loop
];

/// Laps that never reach a fixed point are still simulated exactly, but
/// `timer_fast_forward` gives up after a few of them and backs off, so most
/// of this loop runs in the fused loop instead of being simulated lap by lap.
#[test]
fn timer_counting_loop_matches_step_one_and_backs_off() {
    let make = || timer_busy_wait(&TIMER_COUNTING_LOOP, 0x4005_4028);
    check(make, 300);
    let exit = first_counter_change(&make);
    compare_ticks(make, exit - 150, exit + 150);
    let mut probe = make();
    probe.run_until(Tick(40_000));
    assert!(
        probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
        "counting loop never completed a wait"
    );
    assert!(
        probe.poll_ff_ticks() < 10_000,
        "non-fixed-point laps must back off: {}",
        probe.poll_ff_ticks()
    );
}

#[test]
fn timer_store_loop_is_not_fast_forwarded() {
    let make = || {
        let mut sys = settled(parked_loop());
        load(&TIMER_STORE_LOOP, 0x2000_0000, &mut sys);
        sys.core0.cpu.pc = 0x2000_0000;
        sys.core0.cpu.r[2] = 0x4005_4028; // TIMERAWL
        sys.core0.cpu.r[5] = 0x2000_0800;
        sys.core0.cpu.r[4] = 0;
        sys
    };
    check(make, 300);
    let mut probe = make();
    probe.run_until(Tick(40_000));
    assert_eq!(
        probe.poll_ff_ticks(),
        0,
        "a lap that stores to SRAM must never be fast-forwarded"
    );
}

#[test]
fn timer_busy_wait_byte_read_matches_step_one() {
    let make = || timer_busy_wait(&TIMER_BUSY_WAIT_BYTE, 0x4005_4028);
    check(make, 300);
    let mut probe = make();
    probe.run_until(Tick(40_000));
    assert_eq!(
        probe.poll_ff_ticks(),
        0,
        "sub-word TIMER reads are not fast-forwarded"
    );
}

#[test]
fn timer_two_reads_straddling_boundary_matches_step_one_and_skips() {
    let make = timer_two_reads;
    check(make, 300);
    let mut probe = make();
    probe.run_until(Tick(40_000));
    assert!(
        probe.poll_ff_ticks() > 0,
        "two-read TIMERAWL lap must be fast-forwarded: {}",
        probe.poll_ff_ticks()
    );
    assert!(
        probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
        "two-read loop never completed a sample"
    );
}

/// The same busy-wait with TIMER_IRQ_0 armed so the alarm fires mid-wait.
fn timer_busy_wait_irq(alarm_us: u32) -> Rp2040System {
    let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
    load(&TIMER_IRQ_HANDLER, 0x2000_0200, &mut sys);
    sys.bus
        .sram_mut()
        .load(0x2000_1040, &0x2000_0201u32.to_le_bytes());
    sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
    sys.core0.scs.nvic.write_reg(0xE000_E100, 1);
    sys.periph.timer.write(Tick(0), 0x38, 1);
    let now_us = (sys.current_tick.0 / 125) as u32;
    sys.periph.timer.write(Tick(0), 0x10, now_us + alarm_us);
    sys
}

#[test]
fn timer_busy_wait_timer_irq_matches_step_one() {
    for us in [3, 7, 13, 20, 37] {
        eprintln!("TIMERAWL busy-wait with alarm at {us}us");
        let make = || timer_busy_wait_irq(us);
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(30_000));
        assert!(
            probe.bus.sram().read32(0x2001_0000).unwrap() > 0,
            "{us}us: alarm did not fire mid-wait"
        );
        if us >= 13 {
            assert!(
                probe.poll_ff_ticks() > 0,
                "{us}us: an alarm beyond the minimum window must still allow skips: {}",
                probe.poll_ff_ticks()
            );
        }
    }
}

#[test]
fn timer_busy_wait_with_inline_pio_matches_step_one_and_skips() {
    for divider in [1, 3] {
        let make = || {
            let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
            pio_program(&mut sys, 0, &SLOW_PULL, divider);
            sys
        };
        check(make, 300);
        let mut probe = make();
        probe.run_until(Tick(40_000));
        assert!(
            probe.poll_ff_ticks() > 0,
            "PIO divider {divider}: TIMERAWL busy-wait must be fast-forwarded: {}",
            probe.poll_ff_ticks()
        );
        assert!(
            probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
            "PIO divider {divider}: busy-wait never completed a wait"
        );
    }
}

#[test]
fn timer_busy_wait_sleeping_core1_matches_step_one_and_skips() {
    let make = || {
        dual(&TIMER_BUSY_WAIT, &[0xBF20, 0xE7FE], |s| {
            s.core0.cpu.r[2] = 0x4005_4028; // TIMERAWL
            s.core0.cpu.r[0] = 40;
            s.core0.cpu.r[1] = 0;
            s.core0.cpu.r[5] = 0x2000_0800;
            s.core0.cpu.r[4] = 0;
        })
    };
    check(make, 300);
    let mut probe = make();
    let start = probe.current_tick.0;
    probe.run_until(Tick(start + 20_000));
    assert!(probe.core1.is_wfe_sleeping(), "core 1 must stay asleep");
    assert!(
        probe.poll_ff_ticks() > 5_000,
        "sleeping core 1 must not block TIMER fast-forward: {}",
        probe.poll_ff_ticks()
    );
    assert!(
        probe.bus.sram().read32(0x2000_0800).unwrap() > 0,
        "core 0 busy-wait never completed a wait"
    );
}

#[test]
fn timer_busy_wait_firmware_matches_step_one_and_skips() {
    for name in ["timer_busy_wait", "timer_busy_wait64"] {
        let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name) else {
            mimop_testkit::toolchain::require_toolchain_or_skip(&format!(
                "{name}: toolchain unavailable"
            ));
            continue;
        };
        eprintln!("{name}");
        compare_every_tick(|| elf_system(&elf), 1_000);
        compare(
            elf_system(&elf),
            elf_system(&elf),
            &[3_000, 10_000, 40_000, 200_000],
        );
        let mut probe = elf_system(&elf);
        probe.run_until(Tick(200_000));
        assert!(
            probe.poll_ff_ticks() > 100_000,
            "{name}: TIMER busy-wait fast-forwarded only {} ticks",
            probe.poll_ff_ticks()
        );
        // Every tick around the end of the first wait after tick 1000 (the
        // next SIO toggle of GPIO 25).
        let mut reference = elf_system(&elf);
        while reference.current_tick.0 < 1_000 {
            reference.step_one();
        }
        let initial = reference.periph.sio.gpio.out();
        while reference.periph.sio.gpio.out() == initial {
            assert!(reference.current_tick.0 < 100_000, "{name}: no toggle");
            reference.step_one();
        }
        let toggle = reference.current_tick.0;
        compare_ticks(|| elf_system(&elf), toggle - 100, toggle + 100);
    }
}

/// Tick at which the SRAM counter at 0x2000_0800 first changes under
/// `step_one` (the end of the first wait of the hand-assembled loops).
fn first_counter_change(make: &dyn Fn() -> Rp2040System) -> u64 {
    let mut reference = make();
    let start = reference.bus.sram().read32(0x2000_0800).unwrap();
    while reference.bus.sram().read32(0x2000_0800).unwrap() == start {
        assert!(
            reference.current_tick.0 < 60_000,
            "the loop never completed a wait"
        );
        reference.step_one();
    }
    reference.current_tick.0
}

type TimerCase = (&'static str, Box<dyn Fn() -> Rp2040System>, bool);

/// The skip stops and the real exiting lap must land on exactly the ticks
/// `step_one` uses: compare every tick around the first wait exit, and
/// around the low-word wrap of the near-wrap presets.
#[test]
fn timer_fast_forward_exits_match_step_one_every_tick() {
    let wrap = (0x1_0000_0000 - (TIMER_NEAR_WRAP & 0xFFFF_FFFF)) * 125;
    let cases: [TimerCase; 6] = [
        (
            "us32",
            Box::new(|| timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028)),
            false,
        ),
        (
            "latched64 near wrap",
            Box::new(|| timer_latched64(&TIMER_LATCHED64, true)),
            true,
        ),
        (
            "latched64 reversed near wrap",
            Box::new(|| timer_latched64(&TIMER_LATCHED64_REVERSED, true)),
            true,
        ),
        (
            "busy_wait_until near wrap",
            Box::new(|| timer_busy_wait_until(true)),
            true,
        ),
        ("two reads", Box::new(timer_two_reads), false),
        (
            "inline PIO div 3",
            Box::new(|| {
                let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
                pio_program(&mut sys, 0, &SLOW_PULL, 3);
                sys
            }),
            false,
        ),
    ];
    for (name, make, near_wrap) in &cases {
        let exit = first_counter_change(make.as_ref());
        eprintln!("{name}: first wait exit at tick {exit}");
        compare_ticks(make, exit - 150, exit + 150);
        if *near_wrap && wrap.abs_diff(exit) > 150 {
            eprintln!("{name}: low-word wrap at tick {wrap}");
            compare_ticks(make, wrap - 150, wrap + 150);
        }
    }
}

/// `loop: ldr r6,[r2] (TIMERAWH); ldr r1,[r5] (TIMEHR); cmp r1,r3; bne exit;`
/// `ldr r1,[r4] (TIMELR); movs r1,#0; cmp r6,r6; b loop; exit: b exit`
const TIMER_STALE_LATCH: [u16; 9] = [
    0x6816, // 0x00 loop: ldr r6, [r2]  TIMERAWH (0 here)
    0x6829, // 0x02 ldr r1, [r5]  TIMEHR (the latch)
    0x4299, // 0x04 cmp r1, r3
    0xD103, // 0x06 bne exit (0x10)
    0x6821, // 0x08 ldr r1, [r4]  TIMELR (refreshes the latch)
    0x2100, // 0x0A movs r1, #0
    0x42B6, // 0x0C cmp r6, r6  (N=0 Z=1 C=1 V=0)
    0xE7F7, // 0x0E b loop
    0xE7FE, // 0x10 exit: b exit
];

/// A lap that returns to an identical `CpuState` but changes the TIMELR
/// latch is not a fixed point: the next lap's TIMEHR read returns the new
/// latch. Here the first lap after the TIMERAWH read reads the stale latch 5
/// (equal to r3) and refreshes it to 0, so the second lap takes `bne exit`.
/// The window is armed first by running the loop with r3 = 0 and a fresh
/// latch (a fixed point that fast-forwards).
#[test]
fn timer_stale_latch_is_not_a_fixed_point() {
    let make = || {
        let mut sys = settled(parked_loop());
        load(&TIMER_STALE_LATCH, 0x2000_0000, &mut sys);
        let cpu = &mut sys.core0.cpu;
        cpu.pc = 0x2000_0000;
        cpu.r[2] = 0x4005_4024; // TIMERAWH
        cpu.r[4] = 0x4005_400C; // TIMELR
        cpu.r[5] = 0x4005_4008; // TIMEHR
        cpu.r[3] = 0;
        sys.run_until(Tick(2_000));
        assert!(sys.poll_ff_ticks() > 0, "arming prelude must fast-forward");
        let cpu = &mut sys.core0.cpu;
        cpu.pc = 0x2000_0000;
        cpu.r[1] = 0;
        cpu.r[6] = 0;
        cpu.r[3] = 5;
        cpu.apsr.n = false;
        cpu.apsr.z = true;
        cpu.apsr.c = true;
        cpu.apsr.v = false;
        sys.periph.timer.set_latched_high(5);
        sys
    };
    let start = make().current_tick.0;
    compare(
        make(),
        make(),
        &[start + 1, start + 9, start + 300, start + 3_000],
    );
    compare_ticks(make, start, start + 400);
    let mut probe = make();
    probe.run_until(Tick(start + 2_000));
    assert_eq!(probe.core0.cpu.pc, 0x2000_0010, "the loop must reach exit");
}

#[test]
fn timer_dual_core_latency_reads_match_step_one() {
    let make = || {
        dual(&TIMER_TIMELR_SPIN, &TIMER_TIMEHR_SPIN, |s| {
            s.core0.cpu.r[4] = 0x4005_400C; // TIMELR
            s.core1.cpu.r[5] = 0x4005_4008; // TIMEHR
        })
    };
    compare(make(), make(), &LADDER);
    compare_every_tick(make, 300);
}

#[test]
fn uart_fifo_timeout_and_threshold_irqs_match_single_step() {
    let Some(elf) = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "uart_fifo_irq")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("uart_fifo_irq: toolchain unavailable");
        return;
    };
    for count in [6usize, 18] {
        let make = || {
            let mut sys = elf_system(&elf);
            sys.run_until(Tick(2_000));
            for byte in 0..count {
                assert!(sys.push_uart_rx_paced(0, b'a' + byte as u8).is_accepted());
            }
            sys
        };
        check(make, 200);
        compare(
            make(),
            make(),
            &[40_000, 80_000, 100_000, 120_000, 150_000, 220_000, 280_000],
        );
        let mut probe = make();
        probe.run_until(Tick(280_000));
        let log = probe.bus.sram();
        assert!(
            log.read32(0x2000_1000).unwrap() >= 1,
            "no UART IRQ for {count} bytes"
        );
        let source = log.read32(0x2000_100c).unwrap();
        assert_ne!(
            source & if count == 6 { 0x40 } else { 0x10 },
            0,
            "wrong IRQ source for {count} bytes: {source:#x}"
        );
        assert_eq!(log.read32(0x2000_1004), Some(count as u32));
    }
}

#[test]
fn watchdog_reset_preserves_same_tick_exception_frame() {
    let mut sys = parked_loop();
    sys.core0.cpu.r[0] = 0x1234_5678;
    sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
    sys.core0.scs.nvic.write_reg(0xE000_E100, 1);
    sys.bus
        .sram_mut()
        .load(0x2000_1040, &0x2000_0201u32.to_le_bytes());
    load(&[0x4770], 0x2000_0200, &mut sys);
    sys.periph.psm.write(8, 1 << 15, WriteKind::Normal);
    sys.set_boot_params(0x2000_0000, 0x2004_0000, 0);
    sys.periph.watchdog.write(4, 1, WriteKind::Normal, 0);
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, 0);
    sys.refresh_system_deadline();
    let deadline = sys.periph.watchdog.deadline();
    sys.run_until(Tick(deadline));
    sys.core0.scs.nvic.set_pending(0);
    sys.step_one();
    assert_eq!(sys.periph.watchdog.read(8, deadline), 1);
    assert_eq!(sys.bus.sram().read32(0x2003_ffe0), Some(0x1234_5678));
}

fn watchdog_spin(load_value: u32, start: u64) -> Rp2040System {
    let mut sys = parked_loop();
    sys.current_tick = Tick(start);
    sys.set_boot_params(0x2000_0000, 0x2004_0000, 0);
    sys.periph.psm.write(8, 0x1ffff, WriteKind::Normal);
    sys.periph
        .watchdog
        .write(4, load_value, WriteKind::Normal, start);
    sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, start);
    sys.refresh_system_deadline();
    sys
}

#[test]
fn watchdog_core1_pause_matches_single_steps() {
    let make = || {
        let mut sys = watchdog_spin(4, 0);
        DebugTarget::halt(&mut sys, 1);
        sys
    };
    compare(make(), make(), &[1, 125, 500, 1_000]);
    let mut probe = make();
    probe.run_until(Tick(1_000));
    assert_eq!(probe.periph.watchdog.read(8, 1_000), 0);
    assert!(probe.batched_ticks() > 0);
}

#[test]
fn watchdog_deadlines_cross_cpu_only_windows() {
    for start in [0, 1, 63, 124, 125, 126, 255, 256] {
        let make = || watchdog_spin(14, start);
        let mut probe = make();
        probe.run_until(Tick(start + 1300));
        assert!(probe.batched_ticks() > 0, "start {start}");
        assert_eq!(
            probe.periph.watchdog.read(8, start + 1300),
            1,
            "start {start}"
        );
        compare(
            make(),
            make(),
            &[
                start + 1,
                start + 124,
                start + 125,
                start + 749,
                start + 875,
                start + 1000,
                start + 1300,
            ],
        );
    }
}

#[test]
fn watchdog_timeout_in_timer_poll_fast_forward() {
    let make = || {
        let mut sys = timer_busy_wait(&TIMER_BUSY_WAIT, 0x4005_4028);
        sys.periph.psm.write(8, 0x1fffc, WriteKind::Normal);
        sys.periph
            .watchdog
            .write(4, 10, WriteKind::Normal, sys.current_tick.0);
        sys.periph
            .watchdog
            .write(0, 1 << 30, WriteKind::Set, sys.current_tick.0);
        sys.refresh_system_deadline();
        sys
    };
    let mut probe = make();
    probe.run_until(Tick(2000));
    assert!(probe.poll_ff_ticks() > 0);
    assert_eq!(probe.periph.watchdog.read(8, 2000), 1, "watchdog must fire");
    compare(
        make(),
        make(),
        &[1, 124, 125, 249, 250, 500, 626, 1000, 2000],
    );
}

#[test]
fn watchdog_trigger_write_exits_batch() {
    let make = || {
        let mut sys = parked_loop();
        load(&[0xbf00, 0x6001, 0xe7fe], 0x2000_0100, &mut sys);
        sys.core0.cpu.pc = 0x2000_0100;
        sys.core0.cpu.r[0] = 0x4005_a000;
        sys.core0.cpu.r[1] = 1 << 31;
        sys.periph.psm.write(8, 1 << 15, WriteKind::Normal);
        sys.set_boot_params(0x2000_0000, 0x2004_0000, 0);
        sys
    };
    compare(make(), make(), &[1, 2, 3, 4, 20, 300]);
}

#[test]
fn watchdog_dual_pio_dma_windows() {
    let mut cases: Vec<Box<dyn Fn() -> Rp2040System>> = vec![
        Box::new(|| {
            let mut sys = watchdog_spin(8, 0);
            load(&[0xe7fe], 0x2000_0200, &mut sys);
            sys.launch_core1(0x2000_0200, 0x2004_0000, 0);
            sys
        }),
        Box::new(|| {
            let mut sys = pio_with_code(&[0xe7fe]);
            let now = sys.current_tick.0;
            sys.periph.psm.write(8, 0x1fffc, WriteKind::Normal);
            sys.periph.watchdog.write(4, 8, WriteKind::Normal, now);
            sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, now);
            sys.refresh_system_deadline();
            sys
        }),
        Box::new(|| {
            let mut sys = dma_copy();
            let now = sys.current_tick.0;
            sys.periph.psm.write(8, 0x1fffc, WriteKind::Normal);
            sys.periph.watchdog.write(4, 8, WriteKind::Normal, now);
            sys.periph.watchdog.write(0, 1 << 30, WriteKind::Set, now);
            sys.refresh_system_deadline();
            sys
        }),
    ];
    for make in cases.drain(..) {
        let mut probe = make();
        let start = probe.current_tick.0;
        probe.run_until(Tick(start + 1000));
        assert!(probe.batched_ticks() > 0);
        assert_eq!(
            probe.periph.watchdog.read(8, start + 1000),
            1,
            "watchdog must fire"
        );
        compare(
            make(),
            make(),
            &[start + 1, start + 249, start + 500, start + 1000],
        );
    }
}

fn systick_firmware(thread: &[u16], handler: &[u16]) -> Rp2040System {
    let mut sys = parked_loop();
    load(thread, 0x2000_0100, &mut sys);
    load(handler, 0x2000_0200, &mut sys);
    sys.bus
        .sram_mut()
        .load(0x2000_003c, &0x2000_0201u32.to_le_bytes());
    sys.bus
        .sram_mut()
        .load(0x2000_0038, &0x2000_0301u32.to_le_bytes());
    load(&[0x4770], 0x2000_0300, &mut sys);
    sys.core0.cpu.pc = 0x2000_0100;
    sys.write_ppb(0, 0xE000_ED08, 0x2000_0000);
    sys.write_ppb(0, 0xE000_E014, 5);
    sys.write_ppb(0, 0xE000_E010, 7);
    sys
}

fn compare_exception_events(make: impl Fn() -> Rp2040System, ticks: u64) {
    let event = |sys: &Rp2040System| {
        (
            sys.core0.cpu.ipsr,
            sys.core0.cpu.pc,
            sys.core0.scs.scb.pending(),
            sys.core0.sleep_kind(),
        )
    };
    let mut reference = make();
    let initial = event(&reference);
    let mut states = Vec::new();
    for tick in 1..=ticks {
        reference.step_one();
        states.push((tick, event(&reference)));
    }
    let mut batched = make();
    for (index, &(tick, expected)) in states.iter().enumerate() {
        let previous = if index == 0 {
            initial
        } else {
            states[index - 1].1
        };
        let next = states.get(index + 1).map(|state| state.1);
        if expected != previous || next.is_some_and(|next| next != expected) || tick == ticks {
            batched.run_until(Tick(tick));
            assert_eq!(event(&batched), expected, "event tick {}", tick - 1);
        }
    }
    assert!(batched.batched_ticks() > 0);
}

#[test]
fn periodic_systick_event_ticks_match() {
    let make = || systick_firmware(&[0xE7FE], &[0x4770]);
    compare_exception_events(make, 64);
    compare(make(), make(), &[32, 128, 512]);
}

#[test]
fn wfi_systick_event_ticks_match() {
    let make = || systick_firmware(&[0xBF30, 0xE7FD], &[0x4770]);
    compare_exception_events(make, 64);
    compare(make(), make(), &[32, 128, 512]);
}

#[test]
fn pendsv_yield_from_systick_event_ticks_match() {
    let make = || {
        let mut sys = systick_firmware(&[0xE7FE], &[0x4802, 0x4903, 0x6001, 0x4770]);
        sys.bus
            .sram_mut()
            .load(0x2000_020c, &0xE000_ED04u32.to_le_bytes());
        sys.bus
            .sram_mut()
            .load(0x2000_0210, &0x1000_0000u32.to_le_bytes());
        sys.write_ppb(0, 0xE000_ED20, 0x00C0_0000);
        sys
    };
    compare_exception_events(make, 64);
    compare(make(), make(), &[32, 128, 512]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 16, failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn pwm_random_configs_batch_match_step_one(
        slice in 0u32..8, top in 3u32..24, cc in any::<u32>(),
        div_int in 2u32..5, frac in 0u32..16, phase in any::<bool>(),
        inv in 0u32..4, irq in any::<bool>(), route_b in any::<bool>()
    ) {
        let make = || {
            let mut sys = settled(parked_loop());
            let pin = slice * 2 + route_b as u32;
            sys.write_io_bank0(0x4001_4004 + pin * 8, 4);
            let off = slice * 0x14;
            sys.periph.pwm.write(off + 4, div_int * 16 + frac);
            sys.periph.pwm.write(off + 0x0c, cc);
            sys.periph.pwm.write(off + 0x10, top);
            sys.periph.pwm.write(off, 1 | ((phase as u32) << 1) | (inv << 2));
            if irq { sys.periph.pwm.write(0xa8, 1 << slice); }
            sys
        };
        let mut reference = make();
        for target in [17, 65, 257, 600] {
            while reference.current_tick.0 < target { reference.step_one(); }
            let mut candidate = make();
            candidate.run_until(Tick(target));
            assert_same(&reference, &candidate, &format!("random PWM tick {target}"));
            prop_assert!(candidate.batched_ticks() > 0);
        }
    }
}

#[test]
fn dual_one_awake_core1_dma() {
    let make = || {
        dual(&[0xbf20, 0xe7fe], &STORE_LOOP, |s| {
            s.core1.cpu.r[2] = 0x2001_0000;
            dma_channel(s, 0, 0x2001_0000, 0x2002_0000, 64, 2, 0x3f, 0);
        })
    };
    compare_every_tick(make, 48);
    let mut probe = make();
    probe.run_until(Tick(48));
    assert!(probe.core0.is_wfe_sleeping());
    assert!(probe.dma.has_active_channels());
    assert!(probe.fused_dual_ticks() > 40);
    assert_ne!(probe.bus.sram().read32(0x2002_0000), Some(0));
}

const MPU_CTRL: u32 = 0xe000_ed94;

fn assert_protected_state(reference: &Rp2040System, candidate: &Rp2040System) {
    use mimop::state::{SaveState, StateCodec};
    let limit = reference.current_tick;
    assert_same(reference, candidate, &format!("protected limit {limit:?}"));
    assert!(
        reference.save_state_with(StateCodec::Postcard).unwrap()
            == candidate.save_state_with(StateCodec::Postcard).unwrap(),
        "saved state at {limit:?}"
    );
}

fn protected_limits(mut initial: Rp2040System, core: usize, ticks: u64) -> Rp2040System {
    assert!(initial.write_ppb(core, MPU_CTRL, 5));
    let mut reference = initial.fork().unwrap();
    let mut candidate = initial.fork().unwrap();
    for limit in initial.current_tick.0 + 1..=initial.current_tick.0 + ticks {
        reference.step_one();
        candidate = initial.fork().unwrap();
        candidate.run_until(Tick(limit));
        assert_protected_state(&reference, &candidate);
        assert_eq!(candidate.poll_ff_ticks(), 0);
        if reference.is_halted() {
            break;
        }
    }
    candidate
}

#[test]
fn protected_dma_limits() {
    let mut s = settled(parked_loop());
    load(&[0x3001, 0xe7fd], 0x2000_0000, &mut s);
    for i in 0..4 {
        s.bus
            .sram_mut()
            .write32(0x2001_0000 + 4 * i, 0xe7fd_3002 + i);
    }
    dma_channel(&mut s, 0, 0x2001_0000, 0x2000_0000, 4, 2, 0x3f, 1 << 4);
    let s = protected_limits(s, 0, 12);
    assert!(s.core0.cpu.r[0] >= 16);
    assert!(s.code_cache_flushes() >= 2);

    let mut s = toggling_pio();
    pio_program(&mut s, 0, &[0x80a0, 0xe001, 0xe000], 1);
    load(&FSTAT_WORD, 0x2000_0000, &mut s);
    for &(i, v) in &FSTAT_WORD_REGS {
        s.core0.cpu.r[i] = v;
    }
    dma_channel(&mut s, 0, 0x2001_0000, TXF0, 64, 2, 0, 0);
    assert!(protected_limits(s, 0, 24).fused_ticks() > 0);
}

#[test]
fn protected_svc_dma_limits() {
    let mut s = parked_loop();
    load(&[0x6813, 0xdf00, 0x6813, 0xe7fd], 0x2000_0000, &mut s);
    load(&[0x6008, 0x4770], 0x2000_0200, &mut s);
    s.bus.sram_mut().write32(0x2000_102c, 0x2000_0201);
    s.write_ppb(0, 0xe000_ed08, 0x2000_1000);
    s.write_ppb(0, MPU_CTRL + 8, 0x2001_0010);
    s.write_ppb(0, MPU_CTRL + 12, 0x0300_000f);
    s.core0.cpu.r[..3].copy_from_slice(&[0x0600_000f, MPU_CTRL + 12, 0x2001_0000]);
    s.bus.sram_mut().write32(0x2002_0000, 42);
    dma_channel(&mut s, 0, 0x2002_0000, 0x2001_0000, 128, 2, 0x3f, 0);
    let s = protected_limits(s, 0, 48);
    assert_eq!(s.core0.scs.read_mpu(MPU_CTRL + 12), Some(0x0600_000f));
    assert_eq!(s.core0.cpu.r[3], 42);
}

#[test]
fn protected_timer_limits() {
    let mut s = timer_busy_wait_irq(1);
    s.write_ppb(0, MPU_CTRL + 8, 0x10);
    s.write_ppb(0, MPU_CTRL + 12, 0x0300_003f);
    s.core0.cpu.control = 1;
    let s = protected_limits(s, 0, 170);
    assert_eq!(s.bus.sram().read32(0x2001_0000), Some(1));
    assert_eq!((s.core0.cpu.ipsr, s.core0.cpu.control), (0, 1));
}

#[test]
fn protected_dual_limits() {
    for core in 0..2 {
        let s = dual(
            &[0xbf00, 0xbf00, 0xbf00, 0xbf40, 0x3001, 0xe7fd],
            &[0xbf20, 0x3101, 0xe7fd],
            |_| {},
        );
        let s = protected_limits(s, core, 16);
        assert_eq!(s.fused_ticks() > 0, core == 0);
        assert!(s.core1.cpu.r[1] > 0);
        let store = [0x6008, 0x3001, 0xe7fc];
        let s = dual(&store, &store, |s| {
            s.core0.cpu.r[1] = 0x2001_0000;
            s.core1.cpu.r[1] = 0x2001_0010;
        });
        assert_eq!(protected_limits(s, core, 12).fused_dual_ticks(), 0);
    }
    for sleep in [0xbf20, 0xbf30] {
        let mut single = parked_loop();
        single.core0.clear_event();
        load(&[0xbf00, 0xbf00, sleep], 0x2000_0000, &mut single);
        let single = protected_limits(single, 0, 10);
        assert!(single.fused_ticks() > 0 && single.core0.is_sleeping());
        let s = dual(&[0xbf00, sleep], &[0x3101, 0xe7fd], |_| {});
        assert!(protected_limits(s, 0, 10).core0.is_sleeping());
    }
}

#[test]
fn protected_mmio_fetch_limits() {
    use mimop_rp2040::bootrom::{BootMode, BootRom, ROM_SIZE};

    let mut image = vec![0; ROM_SIZE];
    image[..4].copy_from_slice(&0x2004_2000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x101u32.to_le_bytes());
    image[16..20].copy_from_slice(b"Mu\x01\x03");
    let mut initial = parked_loop();
    initial
        .set_boot_mode(BootMode::RomFlash(BootRom::new(image).unwrap()))
        .unwrap();
    let mut initial = settled(initial);
    load(&[0x4700], 0x2000_0100, &mut initial);
    initial.core0.cpu.pc = 0x2000_0100;

    for entry in [0x1400_0001, 0x1400_0005, 0x1800_0001, 0x1800_0021] {
        let mut s = initial.fork().unwrap();
        s.core0.cpu.r[0] = entry;
        let s = protected_limits(s, 0, 3);
        assert_eq!(s.core0.cpu.pc, (entry & !1) + 4);
        assert!(s.fused_ticks() > 0);
    }
}

#[test]
fn protected_mmio_limits() {
    // Enables PIO0 SM0, switches GPIO0 to PIO0, then stops the SM.
    let mut s = toggling_pio();
    load(
        &[
            0x600a, 0x6023, 0xbf00, 0xbf00, 0x6008, 0xbf00, 0x3601, 0xe7fd,
        ],
        0x2000_0000,
        &mut s,
    );
    s.core0.cpu.r[..5].copy_from_slice(&[0, 0x5020_0000, 1, 6, 0x4001_4004]);
    let s = protected_limits(s, 0, 24);
    assert!(s.fused_ticks() > 0);
    assert!(s.core0.cpu.r[6] > 0);
}

#[test]
fn protected_invalid_store_limits() {
    let mut s = parked_loop();
    load(&[0xbf00, 0xbf00, 0x6008], 0x2000_0000, &mut s);
    s.core0.cpu.r[0] = 8;
    s.core0.cpu.r[1] = MPU_CTRL + 4;
    let s = protected_limits(s, 0, 8);
    assert!(s.is_halted());
    assert!(s.halt_reason().unwrap().contains("RNR"));
}

fn protected_compare(initial: Rp2040System, ticks: u64) -> Rp2040System {
    let mut b = initial.fork().unwrap();
    let mut s = initial.fork().unwrap();
    let end = Tick(s.current_tick.0 + ticks);
    for _ in 0..ticks {
        s.step_one();
        if s.is_halted() {
            break;
        }
    }
    b.run_until(end);
    assert!(b.batched_ticks() > 0);
    assert_protected_state(&s, &b);
    b
}

#[test]
fn protection_transitions() {
    for (initial, value, op) in [(0, 5, 0x6008), (5, 0, 0x6008), (0, 1, 0xf380)] {
        let mut s = parked_loop();
        load(
            &[
                0xbf00,
                0xbf00,
                0xbf00,
                op,
                if op == 0xf380 { 0x8814 } else { 0xbf00 },
                0x3201,
                0xe7fd,
            ],
            0x2000_0000,
            &mut s,
        );
        s.core0.cpu.r[0] = value;
        s.core0.cpu.r[1] = MPU_CTRL;
        assert!(s.write_ppb(0, MPU_CTRL, initial));
        let result = protected_compare(s, 80);
        assert!(result.core0.cpu.r[2] > 20);
        if op == 0xf380 {
            assert_eq!(result.core0.cpu.control & 1, 1);
        } else {
            assert_eq!(result.core0.scs.read_mpu(MPU_CTRL), Some(value));
        }
    }
    for second in [&[0xbf20, 0x3101, 0xe7fd][..], &[0x3101, 0xe7fd]] {
        let mut s = dual(&[0xbf00, 0xbf00, 0xbf40, 0x3001, 0xe7fd], second, |_| {});
        assert!(s.write_ppb(1, MPU_CTRL, 5));
        let result = protected_compare(s, 100);
        assert_eq!(result.fused_ticks() + result.fused_dual_ticks(), 0);
        assert!(result.core1.cpu.r[1] > 0);
    }
}

#[test]
fn protection_inline() {
    for mut s in [parked_loop(), toggling_pio(), dma_copy()] {
        if s.dma.has_active_channels() {
            pio_program(&mut s, 0, &[0xe001, 0xe000, 0], 1);
        }
        assert!(s.write_ppb(0, MPU_CTRL, 5));
        let result = protected_compare(s, 120);
        assert!(result.fused_ticks() > 0);
    }
}

#[test]
fn protection_irq() {
    let mut s = wfe_timer_irq();
    load(
        &[0x2001, 0xf380, 0x8814, 0xdf00, 0x3401, 0x3401, 0xe7fb],
        0x2000_0000,
        &mut s,
    );
    load(&[0x4770], 0x2000_0300, &mut s);
    for a in [0x2000_102c, 0x2000_103c] {
        s.bus.sram_mut().write32(a, 0x2000_0301);
    }
    for (a, v) in [(0xe000_e014, 36), (0xe000_e010, 7)] {
        s.write_ppb(0, a, v);
    }
    let result = protected_compare(s, 600);
    assert_eq!(result.core0.cpu.control & 1, 1);
    assert!(result.core0.cpu.r[4] > 20);
    assert_ne!(result.bus.sram().read32(0x2001_0000), Some(0));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]
    #[test]
    fn random_protection(
        ops in prop::collection::vec(0usize..5, 4..24),
        ap in prop::sample::select(vec![0u32, 1, 2, 3, 5, 6, 7]),
        srd in any::<u8>(),
        subregion in 0..8u32,
    ) {
        let mut s = parked_loop();
        // Guarantee a quiet window even when the first data access faults.
        let mut code = vec![0xbf00; 6];
        code.extend(ops.iter().map(|i| [0x3001, 0x6008, 0x6808, 0x3201, 0xbf00][*i]));
        code.push(0xe7fe);
        load(&code, 0x2000_0000, &mut s);
        s.core0.cpu.r[1] = 0x2001_0000 + subregion * 32;
        s.set_fault_policy(mimop::board::FaultPolicy::HaltBeforeDelivery);
        let attr = ap << 24 | u32::from(srd) << 8 | 15;
        for (a, v) in [(MPU_CTRL + 8, 0x2001_0010), (MPU_CTRL + 12, attr), (MPU_CTRL, 5)] {
            assert!(s.write_ppb(0, a, v));
        }
        protected_compare(s, 60);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn dual_random_protection(
        regions in prop::array::uniform2((1u32..8, 0usize..7, any::<u8>(), 0u32..8, any::<bool>())),
        handler in prop::collection::vec(1u16..16, 1..6),
        halt in any::<bool>(),
        first in 3u64..12, second in 13u64..26, end in 90u64..400,
    ) {
        use mimop::{
            board::FaultPolicy,
            state::{SaveState, StateCodec},
        };
        // r0 points to CTRL. RNR selects a higher-priority overlay on the
        // SRAM region that keeps both code and stacks accessible after MSR.
        let code = [
            0x6041, 0x6082, 0x60c3, 0x6004, 0xbf40, 0xbf20, 0xf385, 0x8814, 0xdf00, 0xb406, 0xbc06,
            0xc606, 0x3e08, 0xce06,
            // Even a permissive overlay must eventually fault on the PPB.
            // Later passes run unprivileged, so their MPU stores fault too.
            0x6801, 0xe7ef,
        ];
        let mut reference = dual(&code, &code, |_| {});
        reference.set_fault_policy(if halt {
            FaultPolicy::HaltBeforeDelivery
        } else {
            FaultPolicy::Deliver
        });
        let mut body: Vec<_> = handler.iter().map(|n| 0x3700 | n).collect();
        body.push(0x4770);
        load(&body, 0x2000_0800, &mut reference);
        // HardFault resumes after the fault, or one denied access would end the run.
        body.splice(body.len() - 1.., [0x9b06, 0x3302, 0x9306, 0x4770]);
        load(&body, 0x2000_0900, &mut reference);
        for (n, entry) in [(3, 0x2000_0901), (11, 0x2000_0801)] {
            reference
                .bus
                .sram_mut()
                .write32(0x2000_1000 + 4 * n, entry);
        }
        let attrs = regions.map(|(_, ap, srd, ..)| {
            [0, 1, 2, 3, 5, 6, 7][ap] << 24 | u32::from(srd) << 8 | 15
        });
        for (i, (region, _, _, sub, hfnmi)) in regions.into_iter().enumerate() {
            for (offset, value) in [(8, 0x2000_0000), (12, 0x0300_0025), (0, 5)] {
                assert!(reference.write_ppb(i, MPU_CTRL + offset, value));
            }
            let base = 0x2001_0000 + i as u32 * 0x100;
            let c = if i == 0 {
                &mut reference.core0
            } else {
                &mut reference.core1
            };
            c.cpu.r[..7].copy_from_slice(&[
                MPU_CTRL,
                region,
                base,
                attrs[i],
                5 | u32::from(hfnmi) << 1,
                1,
                base + sub * 32,
            ]);
        }
        let mut batch = reference.fork().unwrap();
        for tick in [first, second, end] {
            while reference.current_tick < Tick(tick) && !reference.is_halted() {
                reference.step_one();
            }
            batch.run_until(Tick(tick));
            prop_assert!(
                reference.save_state_with(StateCodec::Postcard).unwrap()
                    == batch.save_state_with(StateCodec::Postcard).unwrap(),
                "tick {}",
                tick
            );
            if batch.is_halted() {
                break;
            }
        }
        prop_assert!(batch.batched_ticks() > 0);
        prop_assert_eq!(batch.is_halted(), halt);
        for (c, attr) in [(&batch.core0, attrs[0]), (&batch.core1, attrs[1])] {
            prop_assert_eq!(c.cpu.control & 1, 1);
            prop_assert_eq!(c.scs.read_mpu(MPU_CTRL + 12), Some(attr));
            prop_assert!(c.cpu.r[7] > 0);
            if !halt {
                prop_assert!(c.cpu.r[7] > handler.iter().copied().sum::<u16>() as u32);
            }
        }
    }
}

fn rtc_loop(div: u32, code: &[u16]) -> Rp2040System {
    let mut sys = parked_loop();
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.r[0] = RTC_BASE;
    let rtc = &mut sys.periph.rtc;
    rtc.write(Tick::ZERO, 0, div);
    rtc.write(Tick::ZERO, 4, (2024 << 12) | (2 << 8) | 28);
    rtc.write(Tick::ZERO, 8, (23 << 16) | (59 << 8) | 58);
    rtc.write(Tick::ZERO, 12, 17);
    sys
}

#[test]
fn rtc_every_tick_batches() {
    let mut sys = rtc_loop(0, &[0x3101, 0xe7fd]);
    sys.run_until(Tick(10000));
    assert!(sys.batched_ticks() > 9000);
}

fn rtc_slices(initial: Rp2040System, slices: &[u64]) -> Rp2040System {
    let mut candidate = initial.fork().unwrap();
    let mut reference = initial.fork().unwrap();
    for &len in slices {
        let limit = Tick(reference.current_tick.0 + len);
        while reference.current_tick < limit {
            assert!(reference.step_one().is_some());
        }
        candidate.run_until(limit);
        assert_same(&reference, &candidate, &format!("RTC {limit:?}"));
        assert!(
            postcard::to_allocvec(&reference.to_state()).unwrap()
                == postcard::to_allocvec(&candidate.to_state()).unwrap(),
            "RTC {limit:?}"
        );
    }
    candidate
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(2))]
    #[test]
    fn rtc_windows(slices in prop::collection::vec(1u64..400, 4)) {
        let mut slices = slices;
        slices.push(2003);
        for div in [0, 1, 6, 1000] {
            rtc_slices(rtc_loop(div, &[0x69c1, 0x6982, 0xbf00, 0xe7fb]), &slices);
        }
        // The lowered divider can put multiple boundaries before the store.
        let mut code = vec![0xbf00; 41];
        code.extend([0x2102, 0x6001, 0x69c2, 0x21ff, 0x6001, 0x2100, 0x60c1, 0x2101, 0x60c1, 0xe7cc]);
        rtc_slices(rtc_loop(1000, &code), &slices);
        let mut reset = rtc_loop(0, &[0xbf00, 0xbf00, 0x6053, 0x602c, 0x69c1, 0xe7fe]);
        reset.periph.psm.write(8, 0, WriteKind::Normal);
        reset.core0.cpu.r[5] = 0x4005_a000;
        reset.core0.cpu.r[4] = 1 << 31;
        reset.core0.cpu.r[2] = 0x4000_c000;
        reset.core0.cpu.r[3] = 1 << 15;
        let reset = rtc_slices(reset, &slices);
        prop_assert!(!reset.periph.rtc.is_active());
        let mut dma = rtc_loop(0, &[0xe7fe]);
        dma_channel(&mut dma, 0, RTC_BASE + 0x1c, PROBES[0], 128, 2, 63, 1 << 5);
        rtc_slices(dma, &slices);
        for enabled in [false, true] {
            let mut code = vec![0xbf00; 50];
            code.extend([0x2101, 0x6241, 0xe7fe]);
            let mut sys = rtc_loop(6, &code);
            sys.periph.rtc.write(Tick::ZERO, 0x14, 1 << 28);
            sys.periph.rtc.write(Tick::ZERO, 0x10, 1 << 28);
            sys.periph.rtc.write(Tick::ZERO, 0x24, enabled as u32);
            let vtor = 0x2000_1000;
            sys.bus.sram_mut().load(vtor + 4 * (16 + 25), &0x2000_0201u32.to_le_bytes());
            load(&[0x2101, 0x6201, 0x3401, 0x4770], 0x2000_0200, &mut sys);
            sys.core0.scs.nvic.write_reg(0xe000_ed08, vtor);
            sys.core0.scs.nvic.write_reg(0xe000_e100, 1 << 25);
            let sys = rtc_slices(sys, &slices);
            prop_assert!(sys.core0.cpu.r[4] > 0);
        }
    }
}

#[test]
fn rtc_overdue_before_dma() {
    for host in [true, false] {
        let mut sys = rtc_loop(1000, &[0xe7fe, 0x6001, 0xe7fe]);
        for _ in 0..41 {
            sys.step_one();
        }
        if host {
            sys.periph.rtc.write(sys.current_tick, 0, 2);
        } else {
            sys.core0.cpu.pc = 0x2000_0002;
            sys.core0.cpu.r[0] = RTC_BASE + 0x1000;
            sys.core0.cpu.r[1] = 1000 ^ 2;
        }
        dma_channel(&mut sys, 0, RTC_BASE + 0x1c, PROBES[0], 2, 2, 63, 1 << 5);
        let sys = rtc_slices(sys, &[8, 12]);
        assert_eq!(sys.bus.sram().read32(PROBES[0]).unwrap() & 63, 58);
        assert_eq!(sys.bus.sram().read32(PROBES[1]).unwrap() & 63, 11);
    }
}

#[test]
fn wfe_primask_systick_matches_step_one() {
    for sevonpend in [false, true] {
        let make = || {
            let mut sys = systick_firmware(&[0xbf20, 0x3401, 0xe7fe], &[0x4770]);
            sys.core0.clear_event();
            sys.core0.cpu.primask = true;
            sys.core0
                .scs
                .write(0xe000_ed10, u32::from(sevonpend) << 4, 0);
            sys
        };
        compare(make(), make(), &[1, 5, 6, 7, 8, 64]);
        let mut probe = make();
        probe.run_until(Tick(64));
        assert_eq!(probe.is_wfe_sleeping(0), !sevonpend);
        assert_eq!(probe.core0.cpu.r[4], u32::from(sevonpend));
    }
}

#[test]
fn spi_full_fifo_sleeping_dma() {
    use mimop::state::SaveState;
    let make = || {
        let mut sys = dual(&[0xbf20, 0xe7fe], &[0xbf20, 0xe7fe], |_| {});
        sys.step_one();
        sys.periph.clocks.write(0x48, 2048, WriteKind::Normal);
        let spi = &mut sys.periph.spi0;
        spi.write(0, 0xc7);
        spi.write(4, 3);
        spi.write(16, 2);
        spi.write(36, 3);
        sys.bus.sram_mut().write32(0x2001_0000, 0x5a);
        dma_channel(&mut sys, 0, 0x2001_0000, 0x4003_c008, 12, 0, 16, 0);
        dma_channel(&mut sys, 1, 0x4003_c008, 0x2002_0000, 12, 0, 17, 1 << 11);
        sys
    };
    compare_every_tick(make, 36);
    let mut sys = make();
    sys.run_until(Tick(16));
    assert_eq!(sys.periph.spi0.due(), 17);
    assert!(!sys.periph.spi0.tx_space_available());
    let bytes = sys.save_state().unwrap();
    sys.run_pin_reset();
    assert_eq!(sys.periph.spi0.due(), u64::MAX);
    sys.restore_state(&bytes).unwrap();
    sys.run_until(Tick(18));
    assert!(sys.periph.spi0.rx_available());
    assert!(sys.periph.spi0.tx_space_available());
    sys.run_until(Tick(210));
    assert!(!sys.dma.has_active_channels());
    assert_eq!(sys.bus.sram().read32(0x2002_0000).unwrap(), 0x5a);
}

// RP2040 §2.5.2. CH0 wraps its destination over CH1's AL1 registers.
// Each quiet data block chains back to CH0. A null trigger ends the list.
fn control_blocks(blocks: &[(u32, bool)], spi: bool, wake: bool) -> Rp2040System {
    let mut s = dual(&[0xbf20, 0xe7fe], &[0xbf20, 0x3401, 0xe7fe], |s| {
        if wake {
            s.core1.scs.nvic.write_reg(0xe000_e100, 1 << 11);
        }
    });
    if wake {
        load(
            &[0x4801, 0x2102, 0x6001, 0x4770, 0x0400, 0x5000],
            0x2000_0200,
            &mut s,
        );
        s.bus
            .sram_mut()
            .load(0x2000_106c, &0x2000_0201u32.to_le_bytes());
        s.dma.write_reg(0x404, 2, WriteKind::Normal);
    }
    s.step_one();
    assert!(s.core0.is_sleeping() && s.core1.is_sleeping());
    if spi {
        s.periph.clocks.write(0x48, 2048, WriteKind::Normal);
        let port = &mut s.periph.spi0;
        port.write(0, 0xc7);
        port.write(4, 3);
        port.write(16, 2);
        port.write(36, 3);
    }
    let mut addr = 0x2001_0000;
    for &(count, swap) in blocks.iter().chain(&[(0, false)]) {
        let (ctrl, dst) = if spi {
            (1 | (16 << 15), 0x4003_c008)
        } else {
            (9 | (63 << 15) | (1 << 5), 0x2002_0000)
        };
        let ctrl = ctrl | (1 << 21) | (u32::from(swap) << 22);
        for word in [ctrl, 0x2001_1000, dst, count] {
            s.bus.sram_mut().write32(addr, word);
            addr += 4;
        }
    }
    s.bus.sram_mut().write32(0x2001_1000, 0x1234_5678);
    dma_channel(
        &mut s,
        0,
        0x2001_0000,
        0x5000_0050,
        4,
        2,
        63,
        0x30 | (4 << 6) | (1 << 10) | (1 << 21),
    );
    s
}

fn control_slices(initial: Rp2040System, lengths: &[u64]) -> Rp2040System {
    let mut reference = initial.fork().unwrap();
    let mut candidate = initial.fork().unwrap();
    for len in lengths {
        let end = Tick(reference.current_tick.0 + len);
        while reference.current_tick < end {
            assert!(reference.step_one().is_some());
        }
        candidate.run_until(end);
        assert_same(&reference, &candidate, "control block");
        assert!(
            postcard::to_allocvec(&reference.to_state()).unwrap()
                == postcard::to_allocvec(&candidate.to_state()).unwrap(),
            "{end:?}"
        );
    }
    candidate
}

#[test]
fn dma_control_chain() {
    for spi in [false, true] {
        let make = || control_blocks(&[(12, false), (3, true)], spi, true);
        compare_every_tick(make, 30);
        let s = control_slices(make(), &[3, 1, 9, 16, 128, 512]);
        assert!(!s.dma.has_active_channels());
        assert_eq!(s.core1.cpu.r[4], 1);
        if !spi {
            assert_eq!(s.bus.sram().read32(0x2002_0000), Some(0x7856_3412));
        }
    }
}

#[test]
fn dma_control_self_trigger_and_abort() {
    let mut s = control_blocks(&[], false, false);
    // CH2 rewrites its own count on completion. CHAIN_TO=2 disables chaining.
    s.bus.sram_mut().write32(0x2001_2000, 1);
    dma_channel(&mut s, 2, 0x2001_2000, 0x5000_009c, 1, 2, 63, 2 << 11);
    let mut s = control_slices(s, &[1, 2, 5, 17]);
    assert!(s.dma.has_active_channels());
    s.bus.sram_mut().write32(0x2001_2000, 4);
    dma_channel(&mut s, 3, 0x2001_2000, 0x5000_0444, 1, 2, 63, 3 << 11);
    let s = control_slices(s, &[1, 1, 1, 8]);
    assert!(!s.dma.has_active_channels());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    #[test]
    fn dma_control_program(blocks in prop::collection::vec((1u32..12,any::<bool>()),1..8),
        slices in prop::collection::vec(1u64..24,1..8), spi in any::<bool>(), wake in any::<bool>()) {
        let s = control_slices(control_blocks(&blocks, spi, wake), &slices);
        let s = control_slices(s, &[2048]);
        prop_assert!(!s.dma.has_active_channels());
    }
}

#[test]
fn dma_control_flash_with_pad_override() {
    let mut s = control_blocks(&[(4, false)], false, false);
    s.periph.io_bank0.write(0x4001_4004, 5 | (2 << 8));
    assert!(s.periph.io_bank0.needs_precise_gpio());
    let mut bytes = [0; 32];
    for (i, word) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        word.copy_from_slice(
            &s.bus
                .sram()
                .read32(0x2001_0000 + 4 * i as u32)
                .unwrap()
                .to_le_bytes(),
        );
    }
    s.bus.xip_mut().load(0x1000_0000, &bytes);
    s.dma.write_reg(0, 0x1000_0000, WriteKind::Normal);
    let s = control_slices(s, &[12]);
    assert!(!s.dma.has_active_channels());
    assert_eq!(s.bus.sram().read32(0x2002_0000), Some(0x1234_5678));
    assert_eq!(s.batched_ticks(), 12);
}

#[test]
fn dma_control_sniffer_aliases() {
    // RP2040 §2.1.2 and §2.5.5.2. SNIFF_DATA is both an accumulator
    // and a writable operand for the next control block.
    for (alias, expected) in [(0, 0x3c), (1, 0x96), (2, 0xbe), (3, 0x82)] {
        let mut s = dual(&[0xbf20], &[0xbf20], |_| {});
        s.step_one();
        s.dma.write_reg(0x438, 0xaa, WriteKind::Normal);
        s.bus.sram_mut().write32(0x2001_0000, 0x3c);
        dma_channel(
            &mut s,
            0,
            0x2001_0000,
            0x5000_0438 + alias * 0x1000,
            3,
            2,
            63,
            0,
        );
        let s = control_slices(s, &[3]);
        assert_eq!(s.dma.read_reg(0x438), expected);
        assert_eq!(s.batch_exits(), 0);
    }
}

#[test]
fn dma_control_rearms_waiting_channel() {
    let mut s = dual(&[0xbf20], &[0xbf20], |_| {});
    s.step_one();
    // RP2040 §2.5.3. CH1 waits for SPI0 RX until CH0 changes its TREQ.
    let ctrl = 9 | (1 << 11) | (63 << 15);
    s.bus.sram_mut().write32(0x2001_0000, ctrl);
    dma_channel(&mut s, 1, 0x2001_0000, 0x2002_0000, 1, 2, 17, 1 << 11);
    dma_channel(&mut s, 0, 0x2001_0000, 0x5000_0050, 2, 2, 63, 0);
    let s = control_slices(s, &[2]);
    assert_eq!(s.bus.sram().read32(0x2002_0000), Some(ctrl));
    assert_eq!(s.dma.last_writer(), Some(1));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]
    #[test]
    fn dma_alias_slices(a in 0u32..12, distance in 1u32..12, alias in 0u32..4,
        words in 1u32..=4, size in 0u32..3, count in 1u32..65,
        quiet in any::<bool>(), ring in 0u32..9, divider in 1u32..24,
        target in 0u32..12, rewrite in 0u32..6, abort in any::<bool>(),
        slices in prop::collection::vec(1u64..18,2..10)) {
        let mut s = control_blocks(&[],false,false);
        s.dma = Default::default();
        let b = (a+distance)%12;
        let c = (0..12).find(|&i| i!=a && i!=b).unwrap();
        pio_program(&mut s,0,&[0x4001,0x8020],divider);
        dma_channel(&mut s,c,0x5020_0020,0x2003_0000,8,2,4,(c<<11)|32);
        let src = 0x2001_1000;
        let list = 0x2001_0000;
        let dst = match rewrite {
            0 => list+words*4,
            1 => 0x5000_0010+a*64,
            2 => 0x5000_0010+b*64,
            3 => 0x5000_0000+a*64,
            _ => 0x2002_0000,
        };
        let ctrl = 1 | (63<<15) | (size<<2) | (ring<<6) | (u32::from(quiet)<<21)
            | (if rewrite<4 {a} else {target} <<11) | if rewrite<4 {0} else {48};
        let n = if rewrite<4 {1} else {count};
        s.bus.sram_mut().write32(src, if rewrite==3 {list+4*words} else {ctrl});
        // §2.5.6.2. Preload the prefix and transfer the suffix through its trigger.
        let block = [[src,dst,n,ctrl],[ctrl,src,dst,n],[ctrl,n,src,dst],[ctrl,dst,n,src]][alias as usize];
        for (i,v) in [src,dst,n].into_iter().enumerate(){
            s.dma.write_reg(b*64+i as u32*4,v,WriteKind::Normal);
        }
        s.dma.write_reg(b*64+16,ctrl,WriteKind::Normal);
        for i in 0..words {
            s.bus.sram_mut().write32(list+i*4,block[(4-words+i) as usize]);
            s.bus.sram_mut().write32(list+(words+i)*4,0);
        }
        let wrap = if words.is_power_of_two(){(1<<10)|((words*4).ilog2()<<6)}else{0};
        dma_channel(&mut s,a,list,0x5000_0000+b*64+alias*16+(4-words)*4,words,2,63,48|wrap|(a<<11));
        let mut s=control_slices(s,&slices);
        if abort {s.dma.write_reg(0x444,(1<<a)|(1<<b)|(1<<c),WriteKind::Normal);}
        control_slices(s,&[1,2,91]);
    }
}

#[test]
fn dma_sleeping_copy_splits() {
    for (size, gap) in [(0, 128), (1, 2), (2, 4), (2, 256)] {
        let mut s = control_blocks(&[], false, false);
        s.dma = Default::default();
        let src = 0x2001_0000;
        s.bus
            .sram_mut()
            .load(src, &std::array::from_fn::<_, 128, _>(|i| i as u8));
        pio_program(&mut s, 0, &[0xe021], 13);
        dma_channel(&mut s, 4, src, src + gap, 32, size, 63, 0x30 | (4 << 11));
        let s = control_slices(s, &[7, 9, 15, 1, 8]);
        assert!(!s.dma.has_active_channels());
        assert!(!s.bus.has_prior_sram_owner());
        assert_eq!(
            s.bus.sram().read8(src + gap + gap.min(16)),
            Some(if gap < 16 { 0 } else { 16 })
        );
    }
}

#[test]
fn dma_sleeping_peripheral_reads() {
    for src in [
        0x4005_4028,
        0x4005_400c,
        0x4005_4008,
        0x4004_c004,
        0x5020_0004,
        0x4003_4018,
        0x4004_4070,
    ] {
        let mut s = control_blocks(&[], false, false);
        s.dma = Default::default();
        s.periph.timer.write(s.current_tick, 0, 37);
        s.periph.timer.set_latched_high(42);
        pio_program(&mut s, 0, &[0xe021], 13);
        dma_channel(&mut s, 5, src, 0x2002_0000, 256, 2, 63, 32 | (5 << 11));
        let s = control_slices(s, &[1, 7, 124, 123, 1]);
        assert_eq!(
            s.periph.timer.latched_high(),
            if src == 0x4005_400c { 37 } else { 42 }
        );
    }
}

#[test]
fn dma_sleeping_retirement_order() {
    // §2.5.2–3. Read the live count before decrement, then retrigger
    // through an alias. A second contender exercises priority cursors.
    for flags in [0, 2, 3 << 6, 1 << 22, 1 << 23] {
        let mut s = control_blocks(&[], false, false);
        s.dma = Default::default();
        s.dma
            .write_reg(0x434, 1 | (6 << 1) | (15 << 5), WriteKind::Normal);
        dma_channel(
            &mut s,
            6,
            0x5000_0188,
            0x5000_019c,
            3,
            2,
            63,
            flags | (6 << 11),
        );
        let mut s = control_slices(s, &[1, 2, 5]);
        dma_channel(&mut s, 8, 0x2001_0000, 0x2002_0000, 6, 2, 63, 8 << 11);
        let mut s = control_slices(s, &[1, 1, 3, 7]);
        s.dma.write_reg(0x444, 1 << 6, WriteKind::Normal);
        control_slices(s, &[1, 2, 7]);
    }
}

#[test]
fn dma_sleeping_retrigger_from_memory() {
    // §2.5.6.2. A chain and an alias trigger can target the same channel.
    // A busy target keeps its live count even when the reload changes.
    for alias in [0, 0x1000, 0x2000, 0x3000] {
        let mut s = control_blocks(&[], false, false);
        s.dma = Default::default();
        s.bus.sram_mut().write32(0x2001_0000, 5);
        for (off, v) in [
            (0, 0x2001_0000),
            (4, 0x2002_0000),
            (8, 2),
            (16, 1 | 8 | (63 << 15) | (7 << 11)),
        ] {
            s.dma.write_reg(7 * 64 + off, v, WriteKind::Normal);
        }
        dma_channel(
            &mut s,
            9,
            0x2001_0000,
            0x5000_01dc + alias,
            1,
            2,
            63,
            7 << 11,
        );
        let s = control_slices(s, &[2, 1, 7]);
        assert!(!s.dma.has_active_channels());
        assert_eq!(s.dma.last_writer(), Some(7));
    }
}

#[test]
fn dma_sleeping_pio_feedback() {
    for override_bits in [0, 2 << 8] {
        let mut s = control_blocks(&[(96, false)], false, false);
        s.write_io_bank0(0x4001_4004, 6 | override_bits);
        pio_program(&mut s, 0, &[0xe081, 0xe001, 0xe000, 0xe080], 1);
        pio_program(&mut s, 1, &[0x20a0, 0x4001, 0x2020, 0x4001], 2);
        s.step_one();
        let s = control_slices(s, &[1, 7, 3, 51]);
        assert!(s.batched_ticks() > 0);
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn dma_pio_clock_edges(
        words in prop::collection::vec((0usize..7, 0u16..32), 6),
        frac in any::<u8>(), slices in prop::collection::vec(1u64..64, 4),
    ) {
        let mut s = control_blocks(&[], false, false);
        s.dma = Default::default();
        s.write_io_bank0(0x4001_4004, 6);
        let mut program = vec![0x6001, 0x4001];
        for (op, field) in words {
            program.push([0x6001,0x4001,0xc020,0xc040,0x8020,0x80a0,0x0040][op] | field << 8);
        }
        pio_program(&mut s, 0, &program, 5);
        let p = &mut s.periph.pio0;
        let now = s.current_tick;
        for i in 0..3 {
            let base = 0xc8 + 24*i;
            p.write_reg(base, ((5-2*i)<<16) | (u32::from(frac)<<8), WriteKind::Normal, now);
            p.write_reg(base+4,7<<12,WriteKind::Normal,now);
            // §3.5.4. Two-bit thresholds and independent TX/RX joins.
            p.write_reg(base+8,(i<<30)|(2<<25)|(2<<20)|(3<<16),WriteKind::Normal,now);
            p.write_reg(base+20,(1<<29)|(1<<20),WriteKind::Normal,now);
        }
        p.set_ctrl(7,now);
        dma_channel(&mut s,0,0x2001_0000,0x5020_0010,16,2,0,0);
        dma_channel(&mut s,1,0x5020_0020,0x2002_0000,16,2,4,1<<11);
        dma_channel(&mut s,2,0x2001_0000,0x2003_0000,1024,2,63,2<<11);
        let mut r=s.fork().unwrap();
        let mut s=s.fork().unwrap();
        for (ctrl,len) in [7,5,0x27,0x707].into_iter().zip(slices) {
            for sys in [&mut s,&mut r] {
                sys.periph.pio0.set_ctrl(ctrl,sys.current_tick);
            }
            for n in [1,1,1,1,len] {
                let end=Tick(s.current_tick.0+n);
                s.run_until(end);
                while r.current_tick<end {r.step_one().unwrap();}
                assert_same(&r,&s,"PIO edge");
                prop_assert!(postcard::to_allocvec(&r.periph.pio0).unwrap()==postcard::to_allocvec(&s.periph.pio0).unwrap());
            }
        }
    }
}

fn dma_autopull_edges(display: Option<&str>) {
    let mut s = control_blocks(&[(512, false)], false, false);
    if let Some(pins) = display {
        let spec = format!("st7789,sck=GP18,mosi=GP19,{pins},width=2,height=2");
        s.periph.spi_bus.attach(&spec.parse().unwrap()).unwrap();
        s.write_io_bank0(0x4001_4094, 1);
        s.write_io_bank0(0x4001_409c, 1);
    }
    s.write_io_bank0(0x4001_4004, 6);
    pio_program(&mut s, 0, &[0xe001, 0xe000, 0x7001], 13);
    let now = s.current_tick;
    let p = &mut s.periph.pio0;
    for (reg, value) in [
        (0xcc, 1 << 12),
        (0xe0, 0x18000),
        (0xe8, 1 << 17),
        (0xf4, 1 << 29),
        (0xf0, 2),
        (0, 3),
    ] {
        p.write_reg(reg, value, WriteKind::Normal, now);
    }
    s.step_one();
    if display.is_some() {
        // Sleep Out, which any low pulse on RST undoes. The first slice
        // starts and ends with GP0 high and has such a pulse inside.
        let p = &mut s.periph;
        p.spi_bus.pads(&p.io_bank0, 1 | 1 << 20);
        p.spi_bus.exchange(0, &p.io_bank0, 0, 0x11, 8);
        s = control_slices(s, &[45]);
    }
    let s = control_slices(s, &[1, 2, 3, 5, 8, 13, 21, 34, 55, 89]);
    assert!(s.batched_ticks() > 0);
}

#[test]
fn dma_empty_autopull_between_pin_edges() {
    dma_autopull_edges(None);
}

#[test]
fn dma_empty_autopull_beside_a_display() {
    // GP0 toggles from the PIO: unconnected, a level sampled later, and
    // control inputs that act on each edge.
    for pins in [
        "dc=GP16,cs=GP17,rst=GP20,bl=GP21",
        "dc=GP16,cs=GP17,rst=GP20,bl=GP0",
        "dc=GP16,cs=GP17,rst=GP0,bl=GP21",
        "dc=GP16,cs=GP0,rst=GP20,bl=GP21",
        "dc=GP0,cs=GP17,rst=GP20,bl=GP21",
    ] {
        dma_autopull_edges(Some(pins));
    }
}

#[test]
fn dma_irq_on_idle_pio_clock() {
    let mut s = control_blocks(&[(32, false)], false, true);
    pio_program(&mut s, 0, &[0], 1);
    s.step_one();
    let s = control_slices(s, &[60]);
    assert!(!s.dma.has_active_channels());
}

fn deep_wait(s: &mut Rp2040System, wait: u16) {
    s.write_ppb(0, 0xe000_ed10, 4);
    s.periph.clocks.write(0xac, 0x7fdf, WriteKind::Normal);
    load(&[wait, 0xe7fe], 0x2000_0000, s);
}

#[test]
fn dma_defers_sleep_mask() {
    let mut s = dma_copy();
    deep_wait(&mut s, 0xbf30);
    s.step_one();
    assert!(!s.in_deep_sleep());
    s.run_until(Tick(512));
    assert!(s.in_deep_sleep());
    assert_eq!(s.periph.clocks.read(0xb4), 0x7fdf);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]
    #[test]
    fn sleep_restore_equivalence(
        ops in prop::collection::vec(0x3000u16..0x4000, 1..32),
        wfi in any::<bool>(),
        end in 300u64..1200,
    ) {
        let mut s = parked_loop();
        let wait = if wfi { 0xbf30 } else { 0xbf20 };
        deep_wait(&mut s, wait);
        let mut code = ops;
        code.extend([wait, 0xbf20, 0xe7fe]);
        load(&code, 0x2000_0000, &mut s);
        let mut slow = s.fork().unwrap();
        let mut fast = s.fork().unwrap();
        for t in [64, end] {
            fast.run_until(Tick(t));
            while slow.current_tick < Tick(t) {
                slow.step_one();
            }
            assert!(fast.in_deep_sleep());
            assert_same(&slow, &fast, "sleep");
            // The counters are not part of the state.
            #[cfg(feature = "profile")]
            let profile = std::mem::take(&mut fast.profile);
            fast = fast.fork().unwrap();
            #[cfg(feature = "profile")]
            {
                fast.profile = profile;
            }
        }
        assert_eq!(fast.periph.timer.debug_read(fast.current_tick, 0x28), 0);
    }
}

#[test]
fn dormant_restore_pin_restart() {
    let mut s = parked_loop();
    s.write_io_bank0(0x40014160, 0x800);
    s.set_gpio_input(0);
    let x = &mut s.periph.xosc;
    x.write(12, 1, WriteKind::Normal, 0);
    x.write(0, 0xfabaa0, WriteKind::Normal, 0);
    x.write(8, 0x636f6d61, WriteKind::Normal, 0);
    s.run_until(Tick(5000));
    assert!(s.is_dormant());
    assert_eq!(s.current_tick, Tick(5000));
    assert_eq!(
        s.run_until_stop(Tick(6000)),
        mimop::debug::StopReason::Dormant
    );
    let mut s = s.fork().unwrap();
    s.set_gpio_input(4);
    s.run_until(Tick(7666));
    assert!(!s.periph.xosc.stable(7666));
    s.run_until(Tick(7668));
    assert!(s.periph.xosc.stable(7668));
    assert!(!s.is_dormant());
    assert_eq!(s.periph.timer.debug_read(s.current_tick, 0x28), 0);
}

#[test]
fn gpin_alarm_restarts_rosc() {
    let mut s = parked_loop();
    s.periph.clocks.write(0x6c, 0x880, WriteKind::Normal);
    s.periph.clocks.write(0x70, 512, WriteKind::Normal);
    s.set_gpin_hz(0, 2);
    let rtc = &mut s.periph.rtc;
    for (reg, v) in [(0, 0), (12, 1), (20, 0x10000001), (16, 1 << 28), (36, 1)] {
        rtc.write(Tick(0), reg, v);
    }
    assert_eq!(rtc.next_due(), Some(Tick(125000000)));
    load(&[0x6008, 0xe7fe], 0x20000000, &mut s);
    s.core0.cpu.r[0] = 0x636f6d61;
    s.core0.cpu.r[1] = 0x4006000c;
    s.run_until(Tick(124999999));
    assert!(s.is_dormant());
    assert_eq!(s.periph.rtc.debug_read(44), 0);
    s.run_until(Tick(125000100));
    assert!(!s.is_dormant());
    assert_eq!(s.periph.rtc.debug_read(44), 1);
}

#[test]
fn wake_gates_pause_internal_work_but_not_uart_input() {
    let mut s = parked_loop();
    pio_program(&mut s, 0, &[0xe001, 0xe000], 16);
    s.periph.adc.write(Tick(0), 0, 9);
    s.periph.pwm.write(0, 1);
    let uart = &mut s.periph.uart0;
    uart.write(0x24, 1);
    uart.write(0x2c, 0x70);
    uart.write(0x30, 0x301);
    s.push_uart_rx_paced(0, 42);
    s.push_uart_rx_paced(0, 43);
    let mimop::board::UartRxAccept::Accepted {
        due_tick: Some(last),
    } = s.push_uart_rx_paced(0, 44)
    else {
        panic!()
    };
    s.run_until(Tick(7));
    let p = &mut s.periph;
    assert!(p.uart0.next_wire_due() < 1007 && last > 1007);
    let adc = p.adc.next_due().unwrap().0;
    let pio = p.pio0.next_due().unwrap().0;
    let ctr = p.pwm.read(8);
    p.clocks.write(0xa0, 0x21002, WriteKind::Clr);
    p.clocks.write(0xa4, 0x60, WriteKind::Clr);
    s.run_until(Tick(1007));
    let p = &mut s.periph;
    assert_eq!(p.uart0.next_wire_due(), last);
    assert_eq!(p.adc.next_due().unwrap().0, adc + 1000);
    assert_eq!(p.pio0.next_due().unwrap().0, pio + 1000);
    assert_eq!(p.pwm.read(8), ctr);
    assert_eq!(p.timer.debug_read(s.current_tick, 0x28), 0);
    p.clocks.write(0xa0, u32::MAX, WriteKind::Normal);
    p.clocks.write(0xa4, 0x7fff, WriteKind::Normal);
    s.run_until(Tick(last));
    assert!(!s.periph.uart0.rx_available());
    s.step_one();
    assert_eq!(s.periph.uart0.read_dr() & 255, 44);
}

#[test]
fn sleep_requires_both_deep_and_ends_on_gpio() {
    for deep in [0, 4] {
        let mut s = parked_loop();
        deep_wait(&mut s, 0xbf30);
        s.launch_core1(0x20000001, 0x20030000, 0x20001000);
        s.write_ppb(1, 0xe000ed10, deep);
        s.core0.cpu.primask = true;
        s.write_ppb(0, 0xe000e100, 1 << 13);
        s.write_io_bank0(0x40014100, 2);
        s.run_until(Tick(300));
        assert_eq!(s.in_deep_sleep(), deep != 0);
        assert_eq!(
            s.periph.timer.debug_read(s.current_tick, 0x28),
            if deep == 0 { 2 } else { 0 }
        );
        s.set_gpio_input(1);
        s.run_until(Tick(310));
        assert!(!s.in_deep_sleep());
        assert_eq!(s.periph.clocks.read(0xb4), 0x7fff);
    }
}

#[test]
fn bootsel_level_wakes_without_proc_irq() {
    let mut s = parked_loop();
    s.set_bootsel(false);
    s.periph
        .qspi
        .write(0x4001800c, 2 << 12, WriteKind::Normal, 0, 0, &mut []);
    s.periph
        .qspi
        .write(0x4001804c, 1 << 4, WriteKind::Normal, 0, 0, &mut []);
    s.set_bootsel(false);
    s.refresh_system_deadline();
    s.periph.xosc.write(8, 0x636f6d61, WriteKind::Normal, 0);
    s.run_until(Tick(100));
    assert!(s.is_dormant());
    s.set_bootsel(true);
    assert_eq!(s.periph.qspi.peek(0x40018054, true), 1 << 4);
    s.run_until(Tick(110));
    assert!(!s.is_dormant());
    assert_eq!(s.core0.scs.nvic.pending() & (1 << 14), 0);
}

#[test]
fn rtc_sleep_irq_preserves_timer_phase() {
    let mut s = parked_loop();
    deep_wait(&mut s, 0xbf30);
    s.core0.cpu.primask = true;
    s.write_ppb(0, 0xe000e100, 1 << 25);
    s.periph.clocks.write(0x6c, 0x880, WriteKind::Normal);
    s.set_gpin_hz(0, 125_000);
    for (reg, v) in [(12, 1), (20, 0x10000001), (16, 1 << 28), (36, 1)] {
        s.periph.rtc.write(Tick(0), reg, v);
    }
    s.run_until(Tick(1000));
    assert!(s.in_deep_sleep());
    assert_eq!(s.periph.timer.debug_read(s.current_tick, 0x28), 0);
    s.step_one();
    assert!(!s.in_deep_sleep());
    assert_ne!(s.core0.scs.nvic.pending() & (1 << 25), 0);
    // The tick generator ran on clk_ref all the time.
    s.run_until(Tick(1124));
    assert_eq!(s.periph.timer.debug_read(s.current_tick, 0x28), 0);
    s.step_one();
    assert_eq!(s.periph.timer.debug_read(s.current_tick, 0x28), 1);
}

// RP2040 §§2.11, 2.15 and 4.4.3. A gated loopback frame keeps its remaining bit time.
#[test]
fn spi_retains_shift_across_sleep() {
    for gate in [1 << 24, 1 << 25] {
        let mut s = parked_loop();
        deep_wait(&mut s, 0xbf30);
        s.periph.clocks.write(0x48, 2048, WriteKind::Normal);
        s.periph.clocks.write(0xa8, gate, WriteKind::Clr);
        let spi = &mut s.periph.spi0;
        spi.write(0, 7);
        spi.write(4, 3);
        spi.write(16, 2);
        spi.write(8, 0xa5);
        spi.sync(0, 125000000, 125000000, |_, _| 0);
        let due = spi.due();
        assert_ne!(due, u64::MAX);
        s.run_until(Tick(37));
        assert!(
            s.in_deep_sleep(),
            "{:?} {:?} {:?}",
            s.halt_reason(),
            s.current_tick,
            s.core0.cpu.pc
        );
        let mut copy = s.fork().unwrap();
        for _ in 37..513 {
            assert!(s.step_one().is_some());
        }
        copy.run_until(Tick(513));
        assert_eq!(s.periph.spi0.due(), due + 513);
        use mimop::state::SaveState;
        assert!(s.save_state().unwrap() == copy.save_state().unwrap());
        for sys in [&mut s, &mut copy] {
            sys.periph.clocks.write(0xa8, gate, WriteKind::Set);
            sys.run_until(Tick(514 + due));
            assert_eq!(sys.periph.spi0.read_dr(), 0xa5);
        }
    }
}

// RP2040 §§2.11.2, 2.15. Only WAKE_EN can pause an alarm while awake.
#[test]
fn awake_clock_windows() {
    use mimop::state::SaveState;
    let mut s = parked_loop();
    s.periph.clocks.write(0xac, 32, WriteKind::Clr);
    s.run_until(Tick(1000));
    assert!(s.batched_ticks() > 900);
    s.periph.timer.write(s.current_tick, 0x10, 12);
    // Toggle WAKE_EN1 and SLEEP_EN1 through their XOR aliases.
    load(
        &[0x6008, 0x6088, 0x2240, 0x3a01, 0xd1fd, 0xe7f9],
        0x20000000,
        &mut s,
    );
    s.core0.cpu.r[0] = 32;
    s.core0.cpu.r[1] = 0x400090a4;
    for _ in 0..20 {
        s.step_one().unwrap();
    }
    let mut fast = s.fork().unwrap();
    let mut seed = 37u32;
    for _ in 0..20 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let t = Tick(s.current_tick.0 + 1 + u64::from(seed % 151));
        while s.current_tick < t {
            s.step_one().unwrap();
        }
        fast.run_until(t);
        assert!(
            s.save_state().unwrap() == fast.save_state().unwrap(),
            "{t:?}"
        );
    }
    assert!(fast.batched_ticks() * 10 > (fast.current_tick.0 - 1020) * 9);
}

// RP2040 §§2.11.2, 2.15. WAKE_EN can stop a running PWM mid-window.
#[test]
fn pwm_wake_window_boundary() {
    let mut s = parked_loop();
    s.periph.pwm.write(0, 1);
    load(
        &[0x2240, 0x3a01, 0xd1fd, 0x6008, 0xe7fe],
        0x20000000,
        &mut s,
    );
    s.core0.cpu.r[0] = 1 << 17;
    s.core0.cpu.r[1] = 0x4000b0a0;
    let mut fast = s.fork().unwrap();
    for _ in 0..1000 {
        s.step_one().unwrap();
    }
    fast.run_until(Tick(1000));
    assert_eq!(s.periph.pwm.read(8), fast.periph.pwm.read(8));
    assert!(fast.batched_ticks() > 900);
}

// pico-examples pio/ws2812 and pico-sdk pico_status_led reset delay.
#[test]
fn ws2812_strip_pio() {
    use mimop::components::ws2812::{Order, Strip};
    let Some(elf) = mimop_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), "ws2812_strip")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("ws2812_strip");
        return;
    };
    let start = || {
        let mut sys = elf_system(&elf);
        let strip = Strip::new(4, 2, Order::Grb, 125_000_000).unwrap();
        sys.periph.strips.attach(16, strip).unwrap();
        sys
    };
    let (mut slow, mut fast) = (start(), start());
    let mut seed = 0x912417u32;
    while slow.current_tick.0 < 45_000 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(slow.current_tick.0 + 1 + u64::from(seed % 1301));
        while slow.current_tick < end {
            slow.step_one().unwrap();
        }
        fast.run_until(end);
        assert_eq!(
            format!("{:?}", slow.periph.strips),
            format!("{:?}", fast.periph.strips)
        );
    }
    let frame = fast.periph.strips.frame(fast.current_tick.0).unwrap();
    assert_eq!(
        frame.rgb888,
        (0..8u8)
            .map(|i| i * 36)
            .flat_map(|x| [x, x.wrapping_mul(3), 255 - x])
            .collect::<Vec<_>>()
    );
}

const UART0: u32 = 0x4003_4000;
/// `ldr r2,[r1,#0x18]; tst r2,r0; bne <ldr>; ldr r3,[r1]; adds r4,#1; b <ldr>`: wait for a byte
/// and take it.
const UARTFR_POLL: [u16; 6] = [0x698A, 0x4202, 0xD1FC, 0x680B, 0x3401, 0xE7F9];
const UARTFR_POLL_BYTE: [u16; 6] = [0x7E0A, 0x4202, 0xD1FC, 0x680B, 0x3401, 0xE7F9];
/// The same with a look at the clock in each lap:
/// `ldr r2,[r1,#0x18]; tst r2,r0; beq <take>; ldr r5,[r6]; subs r5,r5,r7; lsrs r5,r5,#5;
/// beq <ldr>; ldr r7,[r6]; adds r2,#0; b <ldr>; take: ldr r3,[r1]; adds r4,#1; b <ldr>`.
const UARTFR_OR_TIMEOUT: [u16; 13] = [
    0x698A, 0x4202, 0xD006, 0x6835, 0x1BED, 0x096D, 0xD0F8, 0x6837, 0x3200, 0xE7F5, 0x680B, 0x3401,
    0xE7F2,
];

fn uart_poll(code: &[u16]) -> Rp2040System {
    let mut sys = settled(parked_loop());
    load(code, 0x2000_0000, &mut sys);
    sys.core0.cpu.pc = 0x2000_0000;
    for (offset, value) in [(0x24, 2), (0x28, 5), (0x2C, 0x70), (0x30, 0x301)] {
        sys.periph.uart0.write(offset, value);
    }
    for (reg, value) in [(0, 1 << 4), (1, UART0), (4, 0), (6, 0x4005_4028), (7, 0)] {
        sys.core0.cpu.r[reg] = value;
    }
    sys
}

/// Bytes arrive while the CPU waits for them, at different distances from the ends of the runs.
#[test]
fn poll_ff_uartfr_matches_step_one_and_skips() {
    for (name, code) in [
        ("word", &UARTFR_POLL[..]),
        ("byte", &UARTFR_POLL_BYTE),
        ("timeout", &UARTFR_OR_TIMEOUT),
    ] {
        let (mut reference, mut candidate) = (uart_poll(code), uart_poll(code));
        for i in 0..60u64 {
            if i % 3 == 0 {
                for sys in [&mut reference, &mut candidate] {
                    assert!(sys.push_uart_rx_paced(0, i as u8).is_accepted());
                }
            }
            let until = candidate.current_tick.0 + 1 + (i * 7) % 23 + i % 5 * 700;
            while reference.current_tick.0 < until {
                reference.step_one();
            }
            candidate.run_until(Tick(until));
            assert_same(&reference, &candidate, &format!("{name} {i}"));
        }
        assert!(candidate.core0.cpu.r[4] > 10, "{name}: no bytes arrived");
        let skipped = candidate.poll_ff_ticks();
        assert!(
            skipped > candidate.current_tick.0 / 2,
            "{name}: {skipped} of {}",
            candidate.current_tick.0
        );
    }
}
