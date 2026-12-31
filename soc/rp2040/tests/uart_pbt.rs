//! Property-based tests for UART model: state machine invariants under random action sequences.

use proptest::prelude::*;

use mimop_rp2040::uart::Uart;

#[derive(Debug, Clone)]
enum UartAction {
    WriteDr(u8),
    ReadDr,
    InjectRx(u8),
    DrainTx,
    SetImsc(u32),
    ClearInt(u32),
}

fn arb_uart_action() -> impl Strategy<Value = UartAction> {
    prop_oneof![
        any::<u8>().prop_map(UartAction::WriteDr),
        Just(UartAction::ReadDr),
        any::<u8>().prop_map(UartAction::InjectRx),
        Just(UartAction::DrainTx),
        (0u32..=0x3F).prop_map(UartAction::SetImsc),
        (0u32..=0x3F).prop_map(UartAction::ClearInt),
    ]
}

fn apply_action(uart: &mut Uart, action: &UartAction) {
    match action {
        UartAction::WriteDr(b) => {
            uart.write(0x000, *b as u32);
        }
        UartAction::ReadDr => {
            uart.read_dr();
        }
        UartAction::InjectRx(b) => {
            uart.inject_rx(*b);
        }
        UartAction::DrainTx => {
            uart.drain_tx();
        }
        UartAction::SetImsc(v) => {
            uart.write(0x038, *v);
        }
        UartAction::ClearInt(v) => {
            uart.write(0x044, *v);
        }
    }
}

proptest! {
    /// FR flags are always self-consistent:
    /// - TXFE and TXFF cannot both be set
    /// - RXFE and RXFF cannot both be set
    #[test]
    fn fr_flags_mutually_exclusive(actions in prop::collection::vec(arb_uart_action(), 0..50)) {
        let mut uart = Uart::new();
        uart.write(0x030, 1 | (1 << 8) | (1 << 9));

        for action in &actions {
            apply_action(&mut uart, action);

            let fr = uart.read(0x018);
            // TXFE and TXFF mutually exclusive
            prop_assert!(
                !((fr & (1 << 7) != 0) && (fr & (1 << 5) != 0)),
                "TXFE and TXFF both set: FR=0x{:X}", fr
            );
            // RXFE and RXFF mutually exclusive
            prop_assert!(
                !((fr & (1 << 4) != 0) && (fr & (1 << 6) != 0)),
                "RXFE and RXFF both set: FR=0x{:X}", fr
            );
        }
    }

    /// MIS always equals RIS & IMSC
    #[test]
    fn mis_equals_ris_and_imsc(actions in prop::collection::vec(arb_uart_action(), 0..50)) {
        let mut uart = Uart::new();
        uart.write(0x030, 1 | (1 << 8) | (1 << 9));

        for action in &actions {
            apply_action(&mut uart, action);

            let ris = uart.read(0x03C);
            let imsc = uart.read(0x038);
            let mis = uart.read(0x040);
            prop_assert_eq!(mis, ris & imsc,
                "MIS ({:#X}) != RIS ({:#X}) & IMSC ({:#X})", mis, ris, imsc);
        }
    }

    /// TX FIFO preserves order (FIFO, not LIFO)
    #[test]
    fn tx_fifo_preserves_order(bytes in prop::collection::vec(any::<u8>(), 1..=32)) {
        let mut uart = Uart::new();
        uart.write(0x030, 1 | (1 << 8));

        for &b in &bytes {
            uart.write(0x000, b as u32);
        }
        let drained = uart.drain_tx();
        prop_assert_eq!(drained, bytes, "TX FIFO should preserve insertion order");
    }

    /// RX FIFO preserves order
    #[test]
    fn rx_fifo_preserves_order(bytes in prop::collection::vec(any::<u8>(), 1..=32)) {
        let mut uart = Uart::new();
        uart.write(0x02C, 1 << 4); // LCR_H.FEN
        for &b in &bytes {
            uart.inject_rx(b);
        }
        let mut read_back = Vec::new();
        for _ in 0..bytes.len() {
            read_back.push(uart.read_dr() as u8);
        }
        prop_assert_eq!(read_back, bytes, "RX FIFO should preserve injection order");
    }

    /// TX FIFO capacity is 32: writes beyond 32 are silently dropped
    #[test]
    fn tx_fifo_capacity(extra_bytes in prop::collection::vec(any::<u8>(), 1..=10)) {
        let mut uart = Uart::new();
        uart.write(0x030, 1 | (1 << 8));

        // Fill to capacity
        for i in 0..32u8 {
            uart.write(0x000, i as u32);
        }
        let fr = uart.read(0x018);
        prop_assert!(fr & (1 << 5) != 0, "TXFF should be set at capacity");
        prop_assert!(fr & (1 << 7) == 0, "TXFE should not be set when full");

        // Extra writes should be dropped
        for &b in &extra_bytes {
            uart.write(0x000, b as u32);
        }

        let drained = uart.drain_tx();
        prop_assert_eq!(drained.len(), 32, "FIFO should still have exactly 32");
        // First 32 bytes should be 0..32
        for (i, &b) in drained.iter().enumerate() {
            prop_assert_eq!(b, i as u8);
        }
    }

    /// RX inject beyond capacity is dropped, existing data intact
    #[test]
    fn rx_fifo_capacity(extra_bytes in prop::collection::vec(any::<u8>(), 1..=10)) {
        let mut uart = Uart::new();
        uart.write(0x02C, 1 << 4); // LCR_H.FEN

        for i in 0..32u8 {
            uart.inject_rx(i);
        }
        let fr = uart.read(0x018);
        prop_assert!(fr & (1 << 6) != 0, "RXFF should be set at capacity");

        for &b in &extra_bytes {
            uart.inject_rx(b);
        }
        // WF-E: dropping a byte on a full FIFO raises the overrun error
        // (UARTRSR.OE / UARTRIS.OEIS), which UARTDR reports in bit 11.
        prop_assert!(uart.read(0x004) & (1 << 3) != 0, "OE should be set by the overrun");

        // Read all — should get original 32
        for i in 0..32u8 {
            prop_assert_eq!(uart.read_dr() as u8, i);
        }
        prop_assert_eq!(
            uart.read_dr() & 0xFF,
            0,
            "RX should be empty after 32 reads"
        );
    }
}

// RP2040 §§2.19, 4.2.4.2 and 4.2.6.1.
#[test]
fn external_cts_changes_are_visible_before_the_next_instruction() {
    let mut sys = mimop_rp2040::system::Rp2040System::new();
    sys.periph.io_bank0.write(0x4001_4014, 2);
    sys.periph.uart0.write(0x38, 2);
    sys.set_gpio_drive(4, 4);
    assert_eq!(sys.periph.uart0.read(0x18) & 1, 0);
    assert_eq!(sys.periph.uart0.read(0x40), 2);
    sys.periph.uart0.write(0x44, 2);
    sys.set_gpio_drive(4, 0);
    assert_eq!(sys.periph.uart0.read(0x18) & 1, 1);
    assert_eq!(sys.periph.uart0.read(0x40), 2);
}
