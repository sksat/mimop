//! `run_until` must agree with the single-tick reference (`step_one`) at
//! dense tick boundaries. `run_until` may batch CPU-only ticks (DESIGN.md
//! §12 "バッチ実行"); these cases cover CPU-only stretches and every path
//! that must stop or refuse a batch: MMIO, SIO FIFO / core1 launch, DMA,
//! PIO, timer alarms + IRQ entry / exception return, WFE sleep, paced UART
//! RX, ADC / RTC deadlines, PWM, a clock-divided PIO SM, IRQ lines raised by
//! an external poke (one per settle source), host GPIO / debug-halt pokes,
//! sub-word MMIO writes, and dual core.

use essiun_core::debug::DebugTarget;
use essiun_core::time::Tick;
use essiun_rp2040::bus::WriteKind;
use essiun_rp2040::snapshot::SnapshotRecorder;
use essiun_rp2040::system::Rp2040System;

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
        sys.core0.nvic,
        sys.core1.nvic,
        sys.halt_reason(),
    );
    s += &format!(
        "sio {:?}\ntimer {:?}\nadc {:?}\nuart0 {:?}\nuart1 {:?}\nspi {:?} {:?}\ni2c {:?} {:?}\n",
        p.sio, p.timer, p.adc, p.uart0, p.uart1, p.spi0, p.spi1, p.i2c0, p.i2c1
    );
    s += &format!(
        "pwm {:?}\nrtc {:?}\nio_bank0 {:?}\nclocks {:?}\nstubs {:?}\ndma {:?}\n",
        p.pwm, p.rtc, p.io_bank0, p.clocks, p.stubs, sys.dma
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

/// A fresh system starts with `gpio_dirty` set, so its first tick always
/// takes `step_one`. Tests that poke state from the host and want the very
/// next `run_until` tick to be a batch candidate settle that tick first.
fn settled(mut sys: Rp2040System) -> Rp2040System {
    sys.step_one();
    sys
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
fn asm_firmware() {
    for name in [
        "blink_simple",
        "blink_toggle",
        "store42",
        "minimal",
        "timer_irq",
        "decode_thrash",
        "multicore_simple",
        "dualcore_idle",
        "dualcore_contention",
    ] {
        let Some(elf) = essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), name)
        else {
            eprintln!("skipping {name}: toolchain unavailable");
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
        "dma_uart_tx",
        "dma_pio_tx",
        "uart_dual_echo",
        "sdk_mc_launch",
    ] {
        let Some(elf) = essiun_testkit::firmware::build_c(env!("CARGO_MANIFEST_DIR"), name) else {
            eprintln!("skipping {name}: toolchain unavailable");
            continue;
        };
        eprintln!("{name}");
        check(|| elf_system(&elf), 400);
    }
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
    sys.core0.nvic.write_reg(0xE000_ED08, 0x2000_1000);
    sys.core0.nvic.write_reg(0xE000_E100, 0x3);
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
        use essiun_core::board::UartRxAccept;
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
        sys.core0.nvic.write_reg(0xE000_E100, 0x7);
        sys.bus
            .sram_mut()
            .load(0x2000_1048, &0x2000_0201u32.to_le_bytes());
        sys
    };
    check(enabled, 200);
    let nvic_pending = || {
        let mut sys = settled(wfe_timer_irq());
        sys.core0.nvic.write_reg(0xE000_E100, 1 << 5);
        sys.bus
            .sram_mut()
            .load(0x2000_1054, &0x2000_0201u32.to_le_bytes());
        sys.core0.nvic.set_pending(5);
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
        essiun_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "blink_simple")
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

/// A PIO SM with CLKDIV > 1 is due only every `period` ticks, so windows
/// open between its steps and must end exactly at each due tick.
#[test]
fn clock_divided_pio_sm() {
    let make = || {
        let mut sys = settled(parked_loop());
        let now = sys.current_tick;
        let pio = &mut sys.periph.pio0;
        let w = |pio: &mut essiun_rp2040::pio::block::PioBlock, off: u32, v: u32| {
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

/// Sub-word MMIO writes (the native path: UART DR, SSPDR, IC_DATA_CMD,
/// PIO TXF) must end a batch like 32-bit ones. Loopback SPI0 with RXIM:
/// the 4th `strb` to SSPDR raises the RX interrupt on that very tick.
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
        sys.periph.spi0.write(0x00, 7); // CR0: 8-bit
        sys.periph.spi0.write(0x14, 0x4); // IMSC: RXIM
        sys.periph.spi0.write(0x04, 0x3); // CR1: LBM | SSE
        settled(sys)
    };
    let mut probe = make();
    probe.run_until(Tick(100));
    assert!(probe.periph.spi0.has_pending_interrupt(), "RXIM raised");
    check(make, 64);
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
        assert_ne!(probe.core0.nvic.pending(), 0, "{name}: line pended");
        assert_eq!(probe.batched_ticks(), 0, "{name}: no window opens");
        check(make, 100);
    }
}
