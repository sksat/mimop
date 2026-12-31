//! Unmodified pico-sdk 2.3.1 examples on the RP2350 SoC.

use std::sync::OnceLock;
use std::time::Instant;

use mimop::time::Tick;
use mimop_rp2350::leniency::Leniency;
use mimop_rp2350::system::{CpuCore, Rp2350System};
use mimop_testkit::firmware::{
    PICO_SDK_HELLO_SERIAL_LINE, PICO_SDK_HELLO_TIMER_PREFIX, SdkElfs, build_pico_sdk_rp2350,
};

const HZ: u64 = 150_000_000;
const TICKS_PER_US: u64 = 150;
const STARTUP_US: u64 = 282 * 256 / 12;
static FIRMWARE: OnceLock<Option<SdkElfs>> = OnceLock::new();

fn firmware() -> Option<&'static SdkElfs> {
    FIRMWARE
        .get_or_init(|| build_pico_sdk_rp2350(env!("CARGO_MANIFEST_DIR")))
        .as_ref()
}

fn assert_leniencies(sys: &Rp2350System) {
    assert_eq!(
        sys.leniencies(),
        vec![
            Leniency::RomLookupIgnoresSecurity,
            Leniency::ResetsAccessUngated,
            Leniency::PllInstantLock,
        ]
    );
}

#[test]
fn uart_host_drain_leniency_covers_both_ports() {
    for port in 0..2 {
        let mut sys = Rp2350System::new();
        assert!(!sys.leniencies().contains(&Leniency::HostDrainBypassedWire));
        let uart = if port == 0 {
            &mut sys.periph.uart0
        } else {
            &mut sys.periph.uart1
        };
        uart.write(0, b'Q' as u32);
        assert_eq!(uart.drain_tx(), b"Q");
        assert!(sys.leniencies().contains(&Leniency::HostDrainBypassedWire));
    }
}

fn advance(sys: &mut Rp2350System, tick: u64) {
    sys.run_until(Tick(tick));
    assert!(!sys.is_halted(), "halt at {tick}: {:?}", sys.halt_reason());
    assert_eq!(sys.current_tick().0, tick);
}

#[test]
fn sdk_hello_watchdog_reboots_and_matches_batch() {
    let Some(fw) = firmware() else { return };
    let expected = b"Clean boot\r\nUpdating watchdog 0\r\nUpdating watchdog 1\r\nUpdating watchdog 2\r\nUpdating watchdog 3\r\nUpdating watchdog 4\r\nWaiting to be rebooted by watchdog\r\nRebooted by Watchdog!\r\n";
    let mut outcomes = Vec::new();
    for batched in [false, true] {
        let mut sys = Rp2350System::new();
        sys.load_elf(&fw.hello_watchdog).unwrap();
        let mut transcript = Vec::new();
        let mut reset_tick = None;
        let mut armed_deadline = None;
        while transcript.len() < expected.len() && sys.current_tick().0 < 30_000_000 {
            let now = sys.current_tick().0;
            let deadline = sys.periph.sysctrl.watchdog.watchdog_deadline();
            if deadline != u64::MAX && reset_tick.is_none() {
                armed_deadline = Some(deadline);
            }
            if batched {
                sys.run_until(Tick(now + 10_000));
            } else {
                sys.step_one();
            }
            if reset_tick.is_none()
                && sys.periph.sysctrl.watchdog.read(8, sys.current_tick().0) == 1
            {
                let armed_deadline = armed_deadline.expect("armed watchdog deadline");
                if !batched {
                    assert_eq!(sys.current_tick().0, armed_deadline + 1);
                } else {
                    assert!(sys.current_tick().0 > armed_deadline);
                }
                reset_tick = Some(armed_deadline + 1);
            }
            if sys.current_tick().0.is_multiple_of(10_000) || reset_tick.is_some() {
                transcript.extend(sys.periph.uart0.drain_tx());
            }
            if sys.is_halted() {
                assert_eq!(
                    sys.halt_reason(),
                    Some("core0 cpu error: Breakpoint { imm8: 0 }")
                );
                break;
            }
        }
        if sys.is_halted() {
            // The SDK's exit BKPT stops CPU time before the final UART
            // frames finish; host drain observes their queued bytes.
            sys.periph.uart0.write(0x30, 0);
        }
        transcript.extend(sys.periph.uart0.drain_tx());
        assert_eq!(transcript, expected);
        let reset_tick = reset_tick.expect("watchdog reset");
        assert!((16_000_000..18_000_000).contains(&reset_tick));
        assert_eq!(sys.periph.sysctrl.watchdog.read(8, sys.current_tick().0), 1);
        outcomes.push((transcript, reset_tick));
    }
    assert_eq!(outcomes[0], outcomes[1]);
}

fn frame_ticks(sys: &Rp2350System) -> u64 {
    let uart = &sys.periph.uart0;
    let (ibrd, fbrd) = (uart.read(0x24), uart.read(0x28));
    let peri = sys
        .periph
        .sysctrl
        .clk_peri_hz(sys.current_tick().0)
        .unwrap();
    assert_eq!(peri, HZ);
    assert!(ibrd > 0);
    (10 * (64 * u64::from(ibrd) + u64::from(fbrd)) * HZ).div_ceil(4 * peri)
}

#[test]
fn sdk_uart_advanced_rx_irq_echo_matches_batch() {
    let Some(fw) = firmware() else { return };
    const HELLO: &[u8] = b"\nHello, uart interrupts\n";
    let mut outputs = Vec::new();
    let mut states = Vec::new();
    for batched in [false, true] {
        let mut sys = Rp2350System::new();
        sys.load_elf(&fw.uart_advanced).unwrap();
        let mut hello = Vec::new();
        while hello.len() < HELLO.len() {
            let now = sys.current_tick().0;
            let next = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 15_000);
            advance(&mut sys, next.max(now + 1));
            hello.extend(sys.periph.uart0.drain_tx());
            assert!(sys.current_tick().0 < 10_000_000);
        }
        assert_eq!(hello, HELLO);
        for byte in b"abc" {
            assert!(sys.push_uart_rx_paced(0, *byte).is_accepted());
        }
        let end = sys.current_tick().0 + 160_000;
        if batched {
            advance(&mut sys, end);
        } else {
            while sys.current_tick().0 < end {
                sys.step_one();
                assert!(!sys.is_halted());
            }
        }
        outputs.push(sys.periph.uart0.drain_tx());
        states.push(format!("{:?}", sys.core0));
    }
    assert_eq!(outputs[0], b"bcd");
    assert_eq!(outputs[0], outputs[1]);
    assert_eq!(states[0], states[1]);
}

fn watch_lines(sys: &mut Rp2350System, end: u64) -> (Vec<u8>, Vec<u64>) {
    let mut bytes = Vec::new();
    let mut lines = Vec::new();
    while sys.current_tick().0 < end {
        let now = sys.current_tick().0;
        let next = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 15_000);
        advance(sys, next.max(now + 1).min(end));
        for byte in sys.periph.uart0.drain_tx() {
            bytes.push(byte);
            if byte == b'\n' {
                lines.push(sys.current_tick().0);
            }
        }
        if bytes.ends_with(b"Done\r\n") {
            break;
        }
    }
    (bytes, lines)
}

#[test]
fn sdk_hello_serial_and_partitioned_replay() {
    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let end = 2_100_000 * TICKS_PER_US;
    let mut single = Rp2350System::new();
    single.load_elf(&fw.hello_serial).unwrap();
    let (bytes, times) = watch_lines(&mut single, end);
    assert_leniencies(&single);
    assert_eq!(bytes, PICO_SDK_HELLO_SERIAL_LINE.repeat(3));
    assert_eq!(times.len(), 3);
    let frame = frame_ticks(&single);
    // SDK stdio flush waits for UARTFR.BUSY before starting the next sleep.
    let line_ticks = 15 * frame;
    for (i, &tick) in times.iter().enumerate() {
        let expected =
            (STARTUP_US + i as u64 * 1_000_000) * TICKS_PER_US + (i as u64 + 1) * line_ticks;
        assert!(
            (expected..=expected + 7_500).contains(&tick),
            "line {i} at {tick}, expected {expected}"
        );
    }
    let mut partitioned = Rp2350System::new();
    partitioned.load_elf(&fw.hello_serial).unwrap();
    let mut replay_bytes = Vec::new();
    let mut replay_times = Vec::new();
    for &target in &[end / 7, end / 3, end * 2 / 3, end] {
        let (part, part_times) = watch_lines(&mut partitioned, target);
        replay_bytes.extend(part);
        replay_times.extend(part_times);
    }
    assert_eq!(replay_bytes, bytes);
    assert_eq!(replay_times, times);
    let mut one_shot = Rp2350System::new();
    one_shot.load_elf(&fw.hello_serial).unwrap();
    advance(&mut one_shot, end);
    assert_eq!(one_shot.periph.uart0.drain_tx(), bytes);
    match (&single.core0, &partitioned.core0) {
        (CpuCore::Arm(a), CpuCore::Arm(b)) => assert_eq!(a.reg, b.reg),
        _ => panic!("expected Arm cores"),
    }
    assert_eq!(single.resolved_gpio, partitioned.resolved_gpio);
    match (&single.core0, &one_shot.core0) {
        (CpuCore::Arm(a), CpuCore::Arm(b)) => assert_eq!(a.reg, b.reg),
        _ => panic!("expected Arm cores"),
    }
    assert_eq!(single.resolved_gpio, one_shot.resolved_gpio);
    eprintln!(
        "sdk_hello_serial_and_partitioned_replay: {:.3}s; UART={:?}; line ticks={times:?}; frame={frame}",
        start.elapsed().as_secs_f64(),
        String::from_utf8_lossy(&bytes)
    );
}

#[test]
fn sdk_blink() {
    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let mut sys = Rp2350System::new();
    sys.load_elf(&fw.blink).unwrap();
    for i in 0..6 {
        advance(
            &mut sys,
            (STARTUP_US + 125_000 + i * 250_000) * TICKS_PER_US,
        );
        assert_eq!(
            sys.resolved_gpio.is_output_high(25),
            i % 2 == 0,
            "half period {i}"
        );
    }
    assert_leniencies(&sys);
    eprintln!(
        "sdk_blink: {:.3}s; UART={:?}",
        start.elapsed().as_secs_f64(),
        sys.periph.uart0.drain_tx()
    );
}

#[test]
fn sdk_hello_timer() {
    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let mut sys = Rp2350System::new();
    sys.load_elf(&fw.hello_timer).unwrap();
    // The SDK arms hardware alarm 3 for the two-second callback. The example
    // busy-spins until then, which takes over 40 seconds in a debug emulator.
    let (bytes, times) = watch_lines(&mut sys, 400_000 * TICKS_PER_US);
    assert_leniencies(&sys);
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(text.as_bytes(), PICO_SDK_HELLO_TIMER_PREFIX);
    assert_eq!(times.len(), 1);
    let expected = STARTUP_US * TICKS_PER_US + 14 * frame_ticks(&sys);
    assert!((expected..=expected + 7_500).contains(&times[0]));
    let timer = &sys.periph.timer0;
    assert_eq!(timer.debug_read(sys.current_tick(), 0x28), 400_000);
    assert_eq!(timer.debug_read(sys.current_tick(), 0x20), 1 << 3);
    assert_eq!(timer.debug_read(sys.current_tick(), 0x3c), 0);
    assert_eq!(
        timer.debug_read(sys.current_tick(), 0x40) & (1 << 3),
        1 << 3
    );
    let alarm_us = u64::from(timer.debug_read(sys.current_tick(), 0x1c));
    assert!(
        alarm_us.abs_diff(times[0] / TICKS_PER_US + 2_000_000) < 150,
        "alarm at {alarm_us} us"
    );
    eprintln!(
        "sdk_hello_timer: {:.3}s; UART={text:?}; line ticks={times:?}",
        start.elapsed().as_secs_f64()
    );
}

fn watch_lines_until_halt(sys: &mut Rp2350System, end: u64) -> (Vec<u8>, Vec<u64>) {
    let mut bytes = Vec::new();
    let mut lines = Vec::new();
    while sys.current_tick().0 < end && !sys.is_halted() {
        let now = sys.current_tick().0;
        let next = sys.periph.uart0.next_tx_due(now).unwrap_or(now + 15_000);
        sys.run_until(Tick(next.max(now + 1).min(end)));
        for byte in sys.periph.uart0.drain_tx() {
            bytes.push(byte);
            if byte == b'\n' {
                lines.push(sys.current_tick().0);
            }
        }
    }
    assert!(sys.is_halted(), "no halt before {end}");
    // Once execution stops at _exit, the wire cannot advance. Use the same
    // PL011 inactive-transmitter host drain used by RP2040 for pending bytes.
    sys.periph.uart0.write(0x30, 0);
    for byte in sys.periph.uart0.drain_tx() {
        bytes.push(byte);
        if byte == b'\n' {
            lines.push(sys.current_tick().0);
        }
    }
    (bytes, lines)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "the example busy-spins 2 s of virtual time; run in release (CI release-equivalence job)"
)]
fn sdk_hello_timer_full() {
    use object::{Object, ObjectSymbol};

    let Some(fw) = firmware() else { return };
    let start = Instant::now();
    let mut sys = Rp2350System::new();
    sys.load_elf(&fw.hello_timer).unwrap();
    let (bytes, times) = watch_lines_until_halt(&mut sys, 12_100_000 * TICKS_PER_US);
    let text = String::from_utf8(bytes).unwrap();
    eprintln!("sdk_hello_timer_full output:\n{text}");
    let lines: Vec<_> = text.split_terminator("\r\n").collect();
    assert_eq!(lines.len(), 16, "{text:?}");
    assert_eq!(lines[0], "Hello Timer!");
    // pico-sdk src/common/pico_time/time.c make_alarm_id packs index 15 << 16 | sequence 1.
    assert_eq!(lines[1], "Timer 983041 fired!");
    assert_eq!(lines[7], "cancelled... 1");
    assert_eq!(lines[14], "cancelled... 1");
    assert_eq!(lines[15], "Done");
    let repeat = |line: &str| -> u64 {
        line.strip_prefix("Repeat at ")
            .unwrap_or_else(|| panic!("unexpected line {line:?}"))
            .parse()
            .unwrap()
    };
    let positive: Vec<_> = lines[2..7].iter().map(|line| repeat(line)).collect();
    let negative: Vec<_> = lines[8..14].iter().map(|line| repeat(line)).collect();

    assert!(positive[0].abs_diff(times[1] / TICKS_PER_US + 500_000) < 3_000);
    for pair in positive.windows(2) {
        let delta = pair[1] - pair[0];
        // The SDK flushes 19 characters at 115200 baud before returning.
        assert!(
            (501_600..501_850).contains(&delta),
            "positive delta {delta}: {positive:?}"
        );
    }
    for pair in negative.windows(2) {
        assert_eq!(pair[1] - pair[0], 500_000, "{negative:?}");
    }
    assert!(
        negative[0].abs_diff(7_500_000 + STARTUP_US + 51 * frame_ticks(&sys) / TICKS_PER_US)
            < 3_000,
        "{negative:?}"
    );
    assert!(times[15] / TICKS_PER_US >= STARTUP_US + 12_000_000);
    assert!(
        (times[15] / TICKS_PER_US)
            .abs_diff(STARTUP_US + 12_000_000 + 73 * frame_ticks(&sys) / TICKS_PER_US)
            < 5_000
    );
    assert!(
        sys.halt_reason().unwrap_or("").contains("Breakpoint"),
        "{:?}",
        sys.halt_reason()
    );
    let file = object::File::parse(&*fw.hello_timer).unwrap();
    let pc = match &sys.core0 {
        CpuCore::Arm(core) => core.reg.pc(),
        _ => panic!("expected Arm core"),
    };
    let in_exit = file.symbols().any(|symbol| {
        matches!(symbol.name(), Ok("_exit" | "__breakpoint"))
            && (symbol.address() as u32 & !1
                ..(symbol.address() as u32 & !1) + symbol.size().max(2) as u32)
                .contains(&pc)
    });
    assert!(in_exit, "PC {pc:#x} is outside _exit/__breakpoint");
    assert_eq!(
        sys.leniencies(),
        vec![
            Leniency::RomLookupIgnoresSecurity,
            Leniency::HostDrainBypassedWire,
            Leniency::ResetsAccessUngated,
            Leniency::PllInstantLock,
        ]
    );
    eprintln!(
        "sdk_hello_timer_full: {:.3}s; UART={text:?}; line ticks={times:?}; PC={pc:#x}",
        start.elapsed().as_secs_f64()
    );
}

#[test]
fn sdk_hello_adc_tracks_injected_voltage() {
    let Some(fw) = firmware() else { return };
    let mut sys = Rp2350System::new();
    sys.periph.set_adc_channel_mv(0, 0);
    sys.load_elf(&fw.hello_adc).unwrap();
    advance(&mut sys, 15_000_000);
    let first = sys.periph.uart0.drain_tx();
    assert_eq!(
        first,
        b"ADC Example, measuring GPIO26\r\nRaw value: 0x000, voltage: 0.000000 V\r\n"
    );
    sys.periph.set_adc_channel_mv(0, 3300);
    advance(&mut sys, 90_000_000);
    let second = sys.periph.uart0.drain_tx();
    assert_eq!(second, b"Raw value: 0xfff, voltage: 3.299194 V\r\n");
    assert_leniencies(&sys);
}

#[test]
fn sdk_onboard_temperature_reads_default_code() {
    let Some(fw) = firmware() else { return };
    let mut sys = Rp2350System::new();
    sys.load_elf(&fw.onboard_temperature).unwrap();
    advance(&mut sys, 15_000_000);
    assert_eq!(
        sys.periph.uart0.drain_tx(),
        b"Onboard temperature = 27.14 C\r\n"
    );
    assert_leniencies(&sys);
}

#[test]
fn sdk_pwm_led_fade_wrap_irq_updates_gpio25() {
    let Some(fw) = firmware() else { return };
    let mut sys = Rp2350System::new();
    sys.load_elf(&fw.pwm_led_fade).unwrap();
    let mut values = Vec::new();
    for tick in (100_000..=2_500_000).step_by(1_000) {
        advance(&mut sys, tick);
        let cc = sys.periph.pwm().read(4 * 0x14 + 0x0c) >> 16;
        if values.last().copied() != Some(cc) {
            values.push(cc);
        }
    }
    assert!(values.len() >= 4, "wrap IRQs: {values:?}");
    for (fade, cc) in values.iter().enumerate() {
        assert_eq!(*cc, (fade * fade) as u32);
    }
    assert!(sys.resolved_gpio.pin_oe(25));
    let ctr = sys.periph.pwm().read(4 * 0x14 + 0x08);
    let next_wrap = sys.current_tick().0 + (65_536 - u64::from(ctr)) * 4;
    advance(&mut sys, next_wrap - 8);
    let mut levels = [false; 2];
    for _ in 0..100 {
        let next = sys.current_tick().0 + 1;
        advance(&mut sys, next);
        let ctr = sys.periph.pwm().read(4 * 0x14 + 0x08);
        let cc = sys.periph.pwm().read(4 * 0x14 + 0x0c) >> 16;
        let high = sys.resolved_gpio.is_output_high(25);
        assert_eq!(high, ctr < cc);
        levels[usize::from(high)] = true;
    }
    assert_eq!(levels, [true, true]);
    assert_leniencies(&sys);
}

#[test]
fn low_power_examples_resume_or_reboot() {
    use mimop_testkit::firmware::build_sdk_fixture;
    for mode in ["sleep", "dormant", "pstate"] {
        for source in ["gpio", "timer"] {
            let name = format!("low_power_{mode}_{source}");
            let Some(elf) = build_sdk_fixture(env!("CARGO_MANIFEST_DIR"), "pico2", &name) else {
                return;
            };
            let mut sys = Rp2350System::new();
            sys.load_elf(&elf).unwrap();
            let gpio = source == "gpio";
            advance(&mut sys, if gpio { 5_000_000 } else { 1_550_000_000 });
            assert_eq!(sys.is_dormant(), mode != "sleep", "{name}");
            let first = sys.periph.uart0.drain_tx();
            let reboot = mode == "pstate";
            assert!(
                String::from_utf8_lossy(&first).contains(if reboot {
                    "Wake up, test run: 0"
                } else {
                    "Wake up, test run: 1"
                }),
                "{name}"
            );
            let mut sys = sys.fork().unwrap();
            if gpio {
                sys.set_external_gpio_input(1 << 15);
            }
            advance(&mut sys, if gpio { 10_000_000 } else { 3_100_000_000 });
            let output = sys.periph.uart0.drain_tx();
            let output = String::from_utf8_lossy(&output);
            assert!(
                output.contains(if reboot {
                    "Wake up, test run: 1"
                } else {
                    "Wake up, test run: 2"
                }),
                "{name}: {output}"
            );
            if reboot {
                assert_eq!(
                    sys.periph.sysctrl.rom.powman.read(0xa0),
                    if gpio { 2 } else { 64 }
                );
            }
        }
    }
}
