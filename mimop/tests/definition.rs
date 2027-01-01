use mimop::definition::BoardConfig;

// Arduino UNO Rev3 schematic, POWER, ADCL and IOH headers. SDA is also A4.
const UNO: &str = r#"
version = 1
[identity]
name = "UNO"
id = "uno"
mcu = "atmega328p"
[electrical]
signals = [{ gpio = 12, label = "A4", aliases = ["PC4", "SDA"] }]
[[connectors]]
id = "IOH"
pads = [{ position = 1, signal = "A4" }, { position = 2, signal = "A4" }]
"#;

#[test]
fn shared_signal_has_unambiguous_names_and_contacts() {
    let parse = |s: &str| BoardConfig::parse("uno.toml", s);
    let board = parse(UNO).unwrap();
    assert_eq!(board.pin("sda"), Some(12));
    for (bad, key) in [
        (UNO.replace("position = 2", "position = 1"), "IOH:1"),
        (UNO.replace("SDA", "pc4"), "pc4"),
        (UNO.replace("signal = \"A4", "signal = \"X"), "IOH:1"),
        (UNO.replace("gpio =", "gpip ="), "gpip"),
    ] {
        let err = parse(&bad).unwrap_err();
        assert!(err.contains("uno.toml") && err.contains(key), "{err}");
    }
}
