use essiun_scenario::dts::{BoardTypeInfo, generate};
#[test]
fn board_metadata_uses_reported_pin_count_and_natural_aliases() {
    let pico2 = BoardTypeInfo::from_board("pico2", &essiun_rp_pico2::Pico2System::new());
    assert_eq!(pico2.gpio_count, 48);
    assert!(pico2.pins.contains(&("GP29".into(), 29)));
    let generated = generate(&[pico2]);
    assert!(generated.find("\"GP2\"").unwrap() < generated.find("\"GP10\"").unwrap());
    assert!(generated.contains("dmaBusError(channel:"));
    assert!(generated.contains("channel: 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11"));
    assert!(generated.contains("uartRxError(port: 0 | 1, error: \"break\"): void;"));
    assert!(generated.contains("/** Halts a BUSY DMA channel"));
    assert!(generated.contains("watchdogReset(): void"));
    assert!(generated.contains("regXor(core: 0 | 1,"));
    assert!(generated.contains("flashXor(addr: number, xor: number): void;"));
}
#[test]
fn unsupported_fault_kinds_are_absent_from_board_type() {
    let nucleo = BoardTypeInfo::from_board(
        "nucleo-f411re",
        &essiun_nucleo_f411re::NucleoF411reSystem::new(),
    );
    let generated = generate(&[nucleo]);
    let board = generated
        .split("\"nucleo-f411re\": {")
        .nth(1)
        .unwrap()
        .split("};")
        .next()
        .unwrap();
    assert!(!board.contains("watchdogReset"));
    assert!(!board.contains("dmaBusError"));
    assert!(board.contains("\"noise\""));
}
#[test]
fn uno_declares_only_its_board_aliases_and_buttons_are_closed() {
    let uno =
        BoardTypeInfo::from_board("arduino-uno", &essiun_arduino_uno::ArduinoUnoSystem::new());
    assert!(uno.pins.iter().any(|(name, _)| name == "D13"));
    assert!(
        !uno.pins
            .iter()
            .any(|(name, _)| name == "GP13" || name == "gpio13")
    );
    let declaration = generate(&[uno]);
    assert!(!declaration.contains("button(name: string)"));
    assert!(declaration.contains("button(name: ButtonOf<B>)"));
}

#[test]
fn declarations_are_stable_and_include_board_maps() {
    let boards = [
        BoardTypeInfo {
            name: "pico".into(),
            pins: vec![("GP2".into(), 2), ("GP25".into(), 25)],
            gpio_count: 30,
            adc_channels: vec![0, 1],
            uart_ports: vec![0, 1],
            buttons: vec!["bootsel".into()],
            ethernet: false,
            fault: Default::default(),
        },
        BoardTypeInfo {
            name: "uno".into(),
            pins: vec![("D13".into(), 5), ("A0".into(), 14)],
            gpio_count: 20,
            adc_channels: vec![0],
            uart_ports: vec![0],
            buttons: vec![],
            ethernet: false,
            fault: Default::default(),
        },
    ];
    let a = generate(&boards);
    assert_eq!(a, generate(&boards));
    for part in [
        "declare module \"essiun-scenario\"",
        "GP25",
        "D13",
        "A0",
        "`${number}${\"s\"|\"ms\"|\"us\"|\"ns\"|\"ps\"|\"fs\"}`",
        "Scenario<B extends BoardName>",
    ] {
        assert!(a.contains(part), "missing {part}");
    }
    assert!(!a.contains("bootsel"));
}

#[path = "common/fake.rs"]
mod fake;

#[test]
fn ethernet_depends_on_board_capabilities() {
    let types = generate(&[
        BoardTypeInfo::from_board("wired", &fake::Fake::default()),
        BoardTypeInfo::from_board("pico2", &essiun_rp_pico2::Pico2System::new()),
    ]);
    assert!(
        types.contains(
            "interface EthernetMap {\n    \"pico2\": NoEthernet;\n    \"wired\": Ethernet;"
        )
    );
    assert!(types.contains("ethernet: EthernetOf<B>"));
}
