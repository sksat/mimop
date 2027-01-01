//! PIO v1 firmware on RP2350, with SDK-generated instruction streams.

use mimop::time::Tick;
use mimop_rp2350::system::Rp2350System;
use mimop_testkit::firmware::build_rp2350_pio;

fn advance(sys: &mut Rp2350System, batched: bool, ticks: u64) {
    let end = Tick(sys.current_tick().0 + ticks);
    if batched {
        sys.run_until(end);
    } else {
        while sys.current_tick() < end && sys.step_one() {}
    }
    assert!(!sys.is_halted(), "{:?}", sys.halt_reason());
    assert_eq!(sys.current_tick(), end);
}

#[test]
fn uart_rx_intr() {
    let Some(elf) = build_rp2350_pio(env!("CARGO_MANIFEST_DIR"), "pico2", "uart_rx_intr") else {
        return;
    };
    let mut results = Vec::new();
    for batched in [false, true] {
        let mut sys = Rp2350System::new();
        sys.load_elf(&elf).unwrap();
        sys.set_external_gpio_input(1 << 3);
        advance(&mut sys, batched, 1_500_000);
        assert!(sys.core1_is_running());
        for core in 0..2 {
            assert!(sys.is_wfe_sleeping(core) || sys.is_wfi_sleeping(core));
        }
        let mut text = sys.periph.uart0.drain_tx();
        assert_eq!(text, b"Starting PIO UART RX interrupt example\r\n");
        // Both cores sleep for over a second. Move TIMER0 just short of
        // the first alarm so the SDK still wakes via its normal interrupt.
        let now = sys.current_tick();
        let timer = &mut sys.periph.timer0;
        let remaining = (timer.next_due(now).unwrap().0 - now.0) / 150;
        assert!((950_000..2_000_000).contains(&remaining));
        timer.write(now, 4, timer.debug_read(now, 0x28) + remaining as u32 - 100);

        // UART1 exposes completed frames, no GPIO4 pad waveform. Replay
        // each 8N1 frame on GPIO3 with one frame of wire latency.
        let uart = &sys.periph.uart1;
        let divisor = 64 * uart.read(0x24) + uart.read(0x28);
        let bit = u64::from(divisor).div_ceil(4);
        assert_eq!(bit, 1302);
        let mut sent = Vec::new();
        while !sent.ends_with(b"\n") {
            assert!(sys.current_tick().0 < 4_000_000, "UART1 {sent:?}");
            if sent.is_empty() {
                advance(&mut sys, batched, 100);
            } else {
                advance(&mut sys, batched, 1);
            }
            for byte in sys.periph.uart1.drain_tx() {
                sent.push(byte);
                let frame = 0x200 | (u16::from(byte) << 1);
                for i in 0..10 {
                    sys.set_external_gpio_input(u64::from((frame >> i) & 1) << 3);
                    advance(&mut sys, batched, bit);
                }
            }
        }
        advance(&mut sys, batched, 100_000);
        text.extend(sys.periph.uart0.drain_tx());
        assert_eq!(
            String::from_utf8_lossy(&text),
            "Starting PIO UART RX interrupt example\r\nHello, world from PIO with interrupts! 0\r\n"
        );
        results.push((
            sent,
            text,
            sys.current_tick(),
            format!("{:?} {:?}", sys.core0, sys.core1),
        ));
    }
    assert_eq!(results[0], results[1]);
}

fn check_fixture(
    board: &str,
    name: &str,
    pins: u64,
    expected: &str,
    make: impl Fn() -> Rp2350System,
) {
    let Some(elf) = build_rp2350_pio(env!("CARGO_MANIFEST_DIR"), board, name) else {
        return;
    };
    let mut results = Vec::new();
    for batched in [false, true] {
        let mut sys = make();
        sys.load_elf(&elf).unwrap();
        sys.set_external_gpio_input(pins);
        let mut text = Vec::new();
        while text.len() < expected.len() && sys.current_tick().0 < 5_000_000 {
            advance(&mut sys, batched, 25_000);
            text.extend(sys.periph.uart0.drain_tx());
        }
        assert_eq!(String::from_utf8_lossy(&text), expected);
        if batched {
            assert!(sys.batched_ticks() > 0);
        }
        results.push((
            text,
            sys.current_tick(),
            format!("{:?}", sys.core0),
            sys.resolved_gpio,
            sys.resolved_gpio_hi,
        ));
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn pio_v1() {
    check_fixture(
        "pico2",
        "pio_v1",
        3 << 10,
        concat!(
            "version\r\nsync\r\nrestart\r\n",
            "irq prev\r\nirq next\r\nwait prev\r\nwait next\r\n",
            "jmppin\r\nin_count\r\npindirs\r\n",
            "put\r\nget\r\nscratch\r\nstatus\r\n",
            "irq0 4-7\r\nirq1 4-7\r\n",
        ),
        Rp2350System::new,
    );
}

#[test]
fn gpio_base() {
    use mimop_rp_common::errata::{Package, Rp2350Stepping, Stepping};
    use mimop_rp2350::errata::{ChipVariant, ErrataConfig};
    let variant = ChipVariant::new(Stepping::Rp2350(Rp2350Stepping::A4), Package::Qfn80).unwrap();
    check_fixture(
        "weact_studio_rp2350b_core",
        "gpio_base",
        (1 << 47) | (1 << 23) | (1 << 40),
        "base 16\r\nout 32\r\nin 47\r\nwindows\r\n",
        || Rp2350System::with_errata(ErrataConfig::new(variant)).unwrap(),
    );
}

// RP2350 §§11.4.10, 11.5.7. Use the SDK assembler's own v1 instruction stream.
#[test]
fn sdk_encodings() {
    check_fixture(
        "pico2",
        "sdk_encodings",
        1 << 10,
        "encodings\r\namethyst\r\n",
        Rp2350System::new,
    );
}

// §11.4.10. Replay the four words from SDK test/pio_encoding_test/encodings.pio.
#[test]
fn hazard3_encodings() {
    let Some(elf) = mimop_testkit::hazard3::assemble(
        0x20000000,
        r#"
        li t0,0x50200000
        li t1,0xe045
        sw t1,0x10(t0)
        li t1,0x80a0
        sw t1,0xd8(t0)
        li t1,0xa027
        sw t1,0xd8(t0)
        li t1,0x400000
        sw t1,0xdc(t0)
        li t1,0xa0e1
        sw t1,0x48(t0)
        li t1,0xa061
        sw t1,0x4c(t0)
        li t1,0xa081
        sw t1,0x50(t0)
        li t1,0xa041
        sw t1,0x54(t0)
        li t1,4
        sw t1,0x58(t0)
        li t1,0x4000
        sw t1,0xcc(t0)
        li t1,1
        sw t1,0(t0)
    "#,
    ) else {
        return;
    };
    for batch in [false, true] {
        let mut s = Rp2350System::new();
        s.load_elf(&elf).unwrap();
        advance(&mut s, batch, 256);
        let p = &s.periph.pio0;
        assert_eq!((p.sm[0].osr, p.sm[0].y, p.gpio_oe()), (0xe045, 0xe045, 5));
    }
}
