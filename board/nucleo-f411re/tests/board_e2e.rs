use essiun_core::board::{BoardSystem, FaultPolicy, LedStates};
use essiun_core::board_io::{BoardInput, BoardSignals};
use essiun_core::time::Tick;
use essiun_nucleo_f411re::NucleoF411reSystem;
use essiun_stm32f411::gpio::PortId;

const HELLO: &[u8] = b"Hello, Nucleo!\r\n";
fn firmware(name: &str) -> Option<Vec<u8>> {
    essiun_testkit::firmware::build_m4_asm(env!("CARGO_MANIFEST_DIR"), name)
}
fn run_trace(elf: &[u8]) -> (Vec<u8>, Vec<(u64, bool)>, u64) {
    let mut board = NucleoF411reSystem::new();
    board.load_elf(elf).unwrap();
    let mut trace = Vec::new();
    let mut previous = false;
    for _ in 0..60_000 {
        assert!(
            board.step_one(),
            "{}",
            board.halt_reason().unwrap_or("stopped")
        );
        let on = board.led_on();
        if on != previous {
            trace.push((board.current_tick().0, on));
            previous = on;
        }
    }
    assert!(!board.is_halted());
    assert_eq!(board.led_states(), LedStates::Single { on: false });
    (board.drain_uart_tx(0), trace, board.current_tick().0)
}
#[test]
fn hello_uart_led_trace_and_determinism() {
    let Some(elf) = firmware("hello") else {
        return;
    };
    let first = run_trace(&elf);
    assert_eq!(first.0, HELLO);
    assert_eq!(first.1.len(), 6);
    for (i, &(tick, on)) in first.1.iter().enumerate() {
        assert_eq!(on, i % 2 == 0);
        if i > 0 {
            let delta = tick - first.1[i - 1].0;
            assert!((100..1000).contains(&delta), "edge {i}: {delta}");
        }
    }
    assert_eq!(first, run_trace(&elf));
}
#[test]
fn brr_sets_frame_period() {
    let Some(elf) = firmware("hello") else {
        return;
    };
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(60_000));
    let frames = board.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2);
    assert_eq!(frames.len(), HELLO.len());
    for pair in frames.windows(2) {
        assert_eq!(pair[1].end.0 - pair[0].end.0, 1390);
    }
    let config = board.uart_tx_line_config(0).unwrap();
    assert_eq!(config.bit_ticks_num / config.bit_ticks_den, 139);
    assert_eq!(config.data_bits, 8);
    // RM0383 §19.6.4: with PCE set, the M-selected word length includes the parity bit.
    for (m, data_bits) in [(0, 7), (1 << 12, 8)] {
        let cr1 = 0x200c | (1 << 10) | m;
        board.soc_mut().cpu_write32(0x4000_440c, cr1).unwrap();
        let config = board.uart_tx_line_config(0).unwrap();
        assert_eq!(config.data_bits, data_bits);
        assert_eq!(
            config.parity,
            essiun_core::board_io::UartParity::Even,
            "CR1.PS = 0"
        );
    }
}
#[test]
fn wrong_af_suppresses_vcp_bytes() {
    let Some(elf) = firmware("wrong_af") else {
        return;
    };
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(60_000));
    assert_eq!(board.drain_uart_tx(0), b"");
    assert!(!board.is_halted());
}
#[test]
fn board_pins_button_and_fault_policy() {
    let mut board = NucleoF411reSystem::new();
    for (name, pin) in [
        ("PA5", 5),
        ("LD2", 5),
        ("LED", 5),
        ("PB0", 16),
        ("PC13", 45),
        ("B1", 45),
        ("PD15", 63),
        ("TX", 2),
        ("PA3", 3),
    ] {
        assert_eq!(board.pin_by_name(name), Some(pin));
        assert_eq!(board.pin_by_name(&board.pin_label(pin)), Some(pin));
    }
    assert_eq!(board.pin_by_name("PE0"), None);
    assert_eq!(board.gpio_output_state().pin_count, 64);
    assert_ne!(board.gpio_pad_levels().unwrap() & (1u64 << 45), 0);
    board.set_button("user", true).unwrap();
    assert_eq!(board.gpio_pad_levels().unwrap() & (1u64 << 45), 0);
    board.set_button("B1", false).unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & (1u64 << 45), 0);
    board.drive_gpio(0, Some(true)).unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & 1, 0);
    assert_eq!(board.fault_policy(), Some(FaultPolicy::HaltBeforeDelivery));
    assert!(
        board
            .set_fault_policy(FaultPolicy::Deliver)
            .unwrap_err()
            .contains("not implemented")
    );
}

#[test]
fn firmware_sysresetreq_keeps_external_button_and_host_pin_levels() {
    let mut board = NucleoF411reSystem::new();
    board.drive_gpio(0, Some(true)).unwrap();
    let mut image = [0xff; 10];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0009u32.to_le_bytes());
    image[8..10].copy_from_slice(&0x6008u16.to_le_bytes());
    board.soc_mut().bus_mut().load_flash(0, &image);
    board.soc_mut().reset().unwrap();
    board.soc_mut().cpu_mut().r[1] = 0xe000_ed0c;
    board.soc_mut().cpu_mut().r[0] = 0x05fa_0004;
    assert!(board.step_one());
    assert_eq!(board.current_tick(), Tick(1));
    let levels = board.gpio_pad_levels().unwrap();
    assert_ne!(levels & (1u64 << 45), 0);
    assert_ne!(levels & 1, 0);
}

#[test]
fn routed_rx_immediate_and_paced_and_host_drive_survives_load() {
    use essiun_core::board::{BoardControl, UartRxAccept};
    let Some(elf) = firmware("hello") else {
        return;
    };
    let mut board = NucleoF411reSystem::new();
    board.drive_gpio(0, Some(true)).unwrap();
    board.load_elf(&elf).unwrap();
    assert_ne!(board.gpio_pad_levels().unwrap() & 1, 0);
    board.run_until(Tick(1000));
    board.push_uart_rx(0, b'A');
    assert_ne!(
        board.soc_mut().cpu_read32(0x4000_4400).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        board.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'A')
    );
    let due = match board.push_uart_rx_paced(0, b'B') {
        UartRxAccept::Accepted {
            due_tick: Some(due),
        } => due,
        other => panic!("paced RX rejected: {other:?}"),
    };
    assert_eq!(due - board.current_tick().0, 1390);
    board.run_until(Tick(due));
    assert_ne!(
        board.soc_mut().cpu_read32(0x4000_4400).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        board.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'B')
    );
}

#[test]
fn paced_host_rx_between_run_chunks_matches_step_one() {
    use essiun_core::board::{BoardControl, UartRxAccept};
    let Some(elf) = firmware("hello") else {
        return;
    };
    let mut stepped = NucleoF411reSystem::new();
    let mut batched = NucleoF411reSystem::new();
    stepped.load_elf(&elf).unwrap();
    batched.load_elf(&elf).unwrap();
    for &limit in &[1000, 2390, 2400, 3800] {
        if limit == 2390 {
            for board in [&mut stepped, &mut batched] {
                assert_eq!(
                    board.push_uart_rx_paced(0, b'R'),
                    UartRxAccept::Accepted {
                        due_tick: Some(2390)
                    }
                );
            }
        }
        while stepped.current_tick().0 < limit {
            assert!(stepped.step_one());
        }
        batched.run_until(Tick(limit));
        assert_eq!(batched.current_tick(), stepped.current_tick());
        assert_eq!(batched.soc().cpu(), stepped.soc().cpu());
        assert_eq!(
            batched.soc().bus().next_event(),
            stepped.soc().bus().next_event()
        );
        assert_eq!(
            batched.soc_mut().cpu_read32(0x4000_4400),
            stepped.soc_mut().cpu_read32(0x4000_4400)
        );
        assert_eq!(
            batched.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2),
            stepped.soc_mut().bus_mut().take_tx_on_pin(PortId::A, 2)
        );
    }
    assert_ne!(
        batched.soc_mut().cpu_read32(0x4000_4400).unwrap() & (1 << 5),
        0
    );
    assert_eq!(
        batched.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'R')
    );
    assert_eq!(
        stepped.soc_mut().cpu_read32(0x4000_4404).unwrap(),
        u32::from(b'R')
    );
}

#[test]
fn paced_rx_keeps_wire_order_across_board_reset() {
    use essiun_core::board::{BoardControl, UartRxAccept};
    let Some(elf) = firmware("hello") else {
        return;
    };
    let due = |accept| match accept {
        UartRxAccept::Accepted {
            due_tick: Some(due),
        } => due,
        other => panic!("paced RX rejected: {other:?}"),
    };
    let mut board = NucleoF411reSystem::new();
    board.load_elf(&elf).unwrap();
    board.run_until(Tick(1000));
    let first = due(board.push_uart_rx_paced(0, b'A'));
    let second = due(board.push_uart_rx_paced(0, b'B'));
    BoardInput::reset(&mut board).unwrap();
    let now = board.current_tick().0;
    board.run_until(Tick(now + 100));
    // The wire still carries the queued bytes, so a new byte follows them.
    let third = due(board.push_uart_rx_paced(0, b'C'));
    assert!(first < second && second < third, "{first} {second} {third}");
}
