use mimop::{BoardRegistry, network::Network, record::input::*};
use std::time::Duration;

/// An Arduino UNO whose D8 follows D2.
fn echo() -> Vec<u8> {
    let words: [u16; 6] = [
        0x9a20, // sbi DDRB, 0
        0x994a, // sbic PIND, 2
        0x9a28, // sbi PORTB, 0
        0x9b4a, // sbis PIND, 2
        0x9828, // cbi PORTB, 0
        0xcffb, // rjmp .-8
    ];
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut record = vec![bytes.len() as u8, 0, 0, 0];
    record.extend(bytes);
    record.push(record.iter().fold(0u8, |a, b| a.wrapping_sub(*b)));
    let hex: String = record.iter().map(|b| format!("{b:02X}")).collect();
    format!(":{hex}\n:00000001FF\n").into_bytes()
}

fn boards(order: [&str; 2]) -> Option<Network> {
    let ping = mimop_testkit::firmware::build_asm(env!("CARGO_MANIFEST_DIR"), "link_ping")?;
    let mut registry = BoardRegistry::new();
    registry.register("pico", mimop_pico::Pico::new);
    registry.register("uno", mimop_arduino_uno::ArduinoUno::new);
    let mut network = Network::new();
    for id in order {
        let mut emulator = registry.create(id).unwrap();
        let firmware = if id == "pico" { ping.clone() } else { echo() };
        emulator.load_firmware(&firmware).unwrap();
        network.add(id, emulator).unwrap();
    }
    Some(network)
}

#[test]
fn boards_answer_each_other_over_wires() {
    let mut ticks = vec![];
    for order in [["pico", "uno"], ["uno", "pico"]] {
        let Some(mut network) = boards(order) else {
            return;
        };
        network.connect(&[("pico", "GP2"), ("uno", "D2")]).unwrap();
        network.connect(&[("uno", "D8"), ("pico", "GP3")]).unwrap();
        // Each of the 20 changes takes the UNO between two and nine cycles of 62.5 ns.
        network.run_for(Duration::from_micros(3)).unwrap();
        assert_eq!(network.take_uart_tx("pico", 0).unwrap(), b"");
        network.run_for(Duration::from_millis(3)).unwrap();
        assert_eq!(
            network.take_uart_tx("pico", 0).unwrap(),
            b"10 round trips\n"
        );
        assert!(network.take_conflicts().is_empty());
        ticks.push(["pico", "uno"].map(|id| network.board(id).unwrap().current_tick()));
    }
    assert_eq!(ticks[0], ticks[1]);
}

#[test]
fn an_open_wire_keeps_the_boards_apart() {
    let Some(mut network) = boards(["pico", "uno"]) else {
        return;
    };
    network.connect(&[("pico", "GP2"), ("uno", "D2")]).unwrap();
    network.run_for(Duration::from_millis(3)).unwrap();
    assert_eq!(network.take_uart_tx("pico", 0).unwrap(), b"");
    // The wire that is missing, by hand.
    for i in 0..20 {
        let level = if i % 2 == 0 { Level::High } else { Level::Low };
        let pin = PinRef::Name("GP3".into());
        network.input("pico", Action::Gpio { pin, level }).unwrap();
        network.run_for(Duration::from_micros(1)).unwrap();
    }
    network.run_for(Duration::from_millis(3)).unwrap();
    assert_eq!(
        network.take_uart_tx("pico", 0).unwrap(),
        b"10 round trips\n"
    );
}

#[test]
fn uarts_talk_over_wires() {
    let dir = env!("CARGO_MANIFEST_DIR");
    let (Some(m0), Some(m33)) = (
        mimop_testkit::firmware::build_asm(dir, "link_uart"),
        mimop_testkit::firmware::build_m33_asm(dir, "link_uart"),
    ) else {
        return;
    };
    let mut registry = BoardRegistry::new();
    registry.register("pico", mimop_pico::Pico::new);
    registry.register("pico2", mimop_pico2::Pico2::new);
    for types in [["pico", "pico"], ["pico2", "pico"], ["pico2", "pico2"]] {
        let mut network = Network::new();
        for (id, board) in ["a", "b"].into_iter().zip(types) {
            let mut emulator = registry.create(board).unwrap();
            let firmware = if board == "pico" { &m0 } else { &m33 };
            emulator.load_firmware(firmware).unwrap();
            network.add(id, emulator).unwrap();
        }
        network.connect(&[("a", "GP4"), ("b", "GP5")]).unwrap();
        network.connect(&[("b", "GP4"), ("a", "GP5")]).unwrap();
        network.run_for(Duration::from_millis(2)).unwrap();
        for id in ["a", "b"] {
            let text = network.take_uart_tx(id, 0).unwrap();
            assert_eq!(text, b"hello\n", "{types:?}: {id}");
        }
        assert!(network.take_conflicts().is_empty());
    }
}
