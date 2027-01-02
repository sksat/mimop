use mimop::definition::Definition;
#[path = "../../cli/src/chips.rs"]
mod chips;
fn parse_board(file: &str, source: &str) -> Result<Definition, String> {
    Definition::parse(file, source, chips::CHIPS)
}

// Arduino UNO Rev3 schematic, POWER, ADCL and IOH headers. SDA is also A4.
const UNO: &str = r#"
version = 1
[identity]
name = "UNO"
id = "uno"
mcu = "atmega328p"
[electrical]
aliases = { A4 = ["PC4", "SDA"] }
[[connectors]]
id = "IOH"
pins = ["A4", "A4"]
"#;

#[test]
fn shared_signal_has_unambiguous_names_and_contacts() {
    let parse = |s: &str| parse_board("uno.toml", s);
    let board = parse(UNO).unwrap();
    assert_eq!(board.pin("sda"), Some(12));
    for (bad, key) in [
        (UNO.replace("pins =", "first = 65535\npins ="), "IOH"),
        (UNO.replace("SDA", "pc4"), "pc4"),
        (UNO.replace("pins = [", "pins = [\"X\", "), "IOH:1"),
        (
            UNO.replace("aliases =", "signals = []\naliases ="),
            "signals",
        ),
        (
            UNO.replace("pins = [", "pins = [{position=1,signal='A4'}, "),
            "line",
        ),
        (UNO.replace("PC4", "PC7"), "PC7"),
        (UNO.replace("SDA", "bad name"), "bad name"),
    ] {
        let err = parse(&bad).unwrap_err();
        assert!(err.contains("uno.toml") && err.contains(key), "{err}");
    }
}

#[test]
fn pico_header_counts_down_and_senses_vsys() {
    let source = include_str!("../../board/pico/board.toml");
    let board = parse_board("pico.toml", source).unwrap();
    assert_eq!(board.pin("GP23"), None);
    let pins = &board.connectors[1].pins;
    assert_eq!((pins[0].position, pins[19].position), (40, 21));
    assert_eq!(pins[1].color.as_deref(), Some("pwr"));
    assert_eq!(pins[1].sense.as_ref().unwrap().divider, 3);
    assert_eq!(pins[2].color.as_deref(), Some("gnd"));
    assert_eq!(pins[6].gpio, Some(28));
    assert_eq!(pins[6].color.as_deref(), Some("gpio"));
    for bad in [
        source.replace("first = 40", "first = 19"),
        source.replace("GP23", "GP30"),
        source.replace("GP23", "GP25"),
        source.replace("[identity]", "[identity]\npackage = 'QFN60'"),
    ] {
        assert!(parse_board("pico.toml", &bad).is_err());
    }
}

#[test]
fn published_definitions() {
    for entry in std::fs::read_dir("../board").unwrap() {
        let path = entry.unwrap().path().join("board.toml");
        if path.exists() {
            let b = parse_board(
                path.to_str().unwrap(),
                &std::fs::read_to_string(&path).unwrap(),
            )
            .unwrap();
            assert_eq!(
                b.identity.id.as_deref(),
                path.parent().unwrap().file_name().unwrap().to_str()
            );
        }
    }
}

#[test]
fn nrf52840_dongle_declares_its_application_vector_fallback() {
    let source = include_str!("../../board/nrf52840-dongle/board.toml");
    let board = parse_board("nrf52840-dongle.toml", source).unwrap();
    let electrical = board.electrical.unwrap();
    assert_eq!(electrical.boot.unwrap().vector_fallback, 0x1000);
    assert_eq!(electrical.supply.unwrap().vddh_mv, 5000);
    assert!(
        parse_board("nrf52840-dongle.toml", &source.replace("0x1000", "0x2000"))
            .unwrap_err()
            .contains("boot.vector_fallback")
    );
    assert!(
        parse_board("nrf52840-dongle.toml", &source.replace("5000", "6000"))
            .unwrap_err()
            .contains("supply.vddh_mv")
    );
    assert!(
        parse_board("nrf52840-dongle.toml", source)
            .unwrap()
            .into_view()
            .unwrap_err()
            .contains("RGB grouping")
    );
}

#[test]
fn starter_boards() {
    // Pico datasheet §2.1, §3.1 and UNO A000066 §3.1, §5.4.
    use mimop::{
        board::Board,
        board_io::BoardSignals,
        state::{SaveState, peek_state_header},
    };
    let mut pico = mimop_pico::Pico::new();
    assert_eq!(pico.board_name(), "pico");
    assert_eq!(
        peek_state_header(&pico.save_state().unwrap()).unwrap().id,
        "rp-pico"
    );
    assert_eq!(pico.pin_by_name("GP25"), Some(25));
    for attached in [true, false] {
        pico.set_usb_attached(attached);
        assert_eq!(pico.usb_attached(), attached);
        pico.set_bootsel(attached);
        assert_eq!(pico.bootsel_pressed(), attached);
    }
    let mut uno = mimop_arduino_uno::ArduinoUno::new();
    assert_eq!(
        peek_state_header(&uno.save_state().unwrap()).unwrap().id,
        "arduino-uno"
    );
    for alias in ["D13", "PB5", "SCK"] {
        assert_eq!(uno.pin_by_name(alias), Some(5));
    }
    assert_eq!(uno.pin_label(5), "D13");
    assert!(!uno.led_on());
    uno.soc_mut().gpio.portb.set_ddr(32);
    uno.soc_mut().gpio.portb.set_port(32);
    assert!(uno.led_on());
}

#[test]
fn morpho_positions_are_keys() {
    // UM1724 rev 17 tables 29 and 32, CN10 pin 18.
    let src = include_str!("../../board/nucleo-l476rg/board.toml");
    let parse = |s: &str| parse_board("l476.toml", s);
    let board = parse(src).unwrap();
    let cn = board.connectors.iter().find(|c| c.id == "CN10").unwrap();
    assert_eq!(cn.pins[17].signal.as_deref(), Some("PB11"));
    for bad in [
        src.replace("CN10", "CX10"),
        src.replace("id = \"CN10\"", "id = \"CN10\"\nfirst = 2"),
        src.replace("\"PB11\", ", ""),
    ] {
        assert!(parse(&bad).is_err());
    }
}

#[test]
fn solder_bridge_selects_one_route() {
    // UM2407 rev 6 tables 14 and 18, SB33/SB35.
    let src = include_str!("../../board/nucleo-h743zi2/board.toml");
    let parse = |s: &str| parse_board("h743.toml", s);
    let default = parse(src).unwrap();
    assert_eq!(default.pin("D11"), default.pin("D22"));
    let alternate = parse(&src.replace("default = \"SB35\"", "default = \"SB33\"")).unwrap();
    assert_eq!(alternate.pin("D11"), Some(7));
    assert_eq!(alternate.pin("D22"), Some(21));
    assert!(parse(&src.replace("CN7:14", "CN7:99")).is_err());
}

#[test]
fn malformed_geometry_names_the_pad() {
    for extra in ["at = { x = nan, y = 2 }", "label = ''"] {
        let source = UNO.replace(r#""A4"]"#, &format!("{{ pin = \"A4\", {extra} }}]"));
        let err = parse_board("header.toml", &source).unwrap_err();
        assert!(err.contains("header.toml: IOH:2"), "{err}");
    }
}
