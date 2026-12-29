//! PIO v1 firmware on RP2350, with SDK-generated instruction streams.

use mimop_core::time::Tick;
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
