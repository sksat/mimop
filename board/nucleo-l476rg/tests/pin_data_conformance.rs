use essiun_nucleo_l476rg::{
    BUTTON_PIN, BUTTON_SIGNAL, FIXED_PINS, LED_LABEL, LED_PIN, LED_SIGNAL, MCU_PACKAGE,
    MCU_USER_NAME, VCP_RX_LABEL, VCP_RX_PIN, VCP_RX_SIGNAL, VCP_TX_LABEL, VCP_TX_PIN,
    VCP_TX_SIGNAL,
};
use essiun_stm32l476::{
    af,
    gpio::{GpioPortInstance, PortId},
};
use roxmltree::Document;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

fn source(name: &str) -> Option<String> {
    let root =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/stm32-open-pin-data");
    let path = root.join(name);
    match fs::read_to_string(&path) {
        Ok(contents) => Some(contents),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && !root.join(".git").exists()
                && !root.join("LICENSE").exists()
                && std::env::var_os("ESSIUN_REQUIRE_PIN_DATA").as_deref()
                    != Some(std::ffi::OsStr::new("1")) =>
        {
            None
        }
        Err(error) => panic!("{}: {error}", path.display()),
    }
}

fn gpio_name(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let bytes = raw.as_bytes();
    if bytes.first() != Some(&b'P')
        || !matches!(bytes.get(1), Some(b'A' | b'B' | b'C' | b'D' | b'H'))
    {
        return None;
    }
    let end = raw[2..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(raw.len(), |n| n + 2);
    let pin = raw[2..end].parse::<u8>().ok()?;
    (pin < 16).then(|| format!("P{}{}", &raw[1..2], pin))
}

#[test]
fn bonded_pads_and_fixed_package_positions_match_xml() {
    let Some(xml) = source("mcu/STM32L476R(C-E-G)Tx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    assert_eq!(doc.root_element().attribute("Package"), Some(MCU_PACKAGE));
    let pins: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("Pin"))
        .collect();
    let bonded: BTreeSet<_> = pins
        .iter()
        .filter(|p| p.attribute("Type") == Some("I/O"))
        .filter_map(|p| gpio_name(p.attribute("Name")?))
        .collect();
    let expected: BTreeSet<_> = PortId::ALL
        .into_iter()
        .flat_map(|port| {
            let letter = port.letter();
            (0..16)
                .filter(move |pin| port.capabilities().pads & (1 << pin) != 0)
                .map(move |pin| format!("P{letter}{pin}"))
        })
        .collect();
    assert_eq!(bonded, expected);
    assert_eq!(FIXED_PINS[0].gpio, format!("PA{LED_PIN}"));
    assert_eq!(FIXED_PINS[1].gpio, format!("PC{}", BUTTON_PIN - 32));
    assert_eq!(FIXED_PINS[2].gpio, format!("PA{VCP_TX_PIN}"));
    assert_eq!(FIXED_PINS[3].gpio, format!("PA{VCP_RX_PIN}"));
    for fixed in FIXED_PINS {
        let pin = pins
            .iter()
            .find(|p| {
                p.attribute("Name")
                    .is_some_and(|n| gpio_name(n).as_deref() == Some(fixed.gpio))
            })
            .unwrap();
        assert_eq!(
            pin.attribute("Position").unwrap().parse::<u8>().unwrap(),
            fixed.position,
            "{}",
            fixed.function
        );
    }
}

#[test]
fn routed_alternate_signals_exist_on_package_pads() {
    let Some(xml) = source("mcu/STM32L476R(C-E-G)Tx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let signals: BTreeMap<_, BTreeSet<_>> = doc
        .descendants()
        .filter(|n| n.has_tag_name("Pin"))
        .filter_map(|p| {
            Some((
                gpio_name(p.attribute("Name")?)?,
                p.children()
                    .filter(|s| s.has_tag_name("Signal"))
                    .filter_map(|s| s.attribute("Name").map(str::to_owned))
                    .collect(),
            ))
        })
        .collect();
    for (id, port, tx, rx, _) in af::SERIAL {
        for (pin, suffix) in [(tx, "TX"), (rx, "RX")] {
            let pad = format!("P{}{pin}", port.letter());
            let signal = format!("{}_{suffix}", id.name());
            assert!(signals[&pad].contains(&signal), "{pad} lacks {signal}");
        }
    }
    for &(port, pin, _, id, ch) in af::TIMERS {
        let pad = format!("P{}{pin}", port.letter());
        let signal = format!("TIM{}_CH{}", id.index() + 2, ch + 1);
        assert!(signals[&pad].contains(&signal), "{pad} lacks {signal}");
    }
}

#[test]
fn nucleo_ioc_matches_board_wiring() {
    let Some(ioc) = source("boards/B40_Nucleo_NUCLEO-L476RG_STM32L476RG_Board_AllConfig.ioc")
    else {
        return;
    };
    let entries: BTreeMap<_, _> = ioc
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    for (key, value) in [
        ("Mcu.UserName", MCU_USER_NAME),
        ("Mcu.Package", MCU_PACKAGE),
        ("PA2.Signal", VCP_TX_SIGNAL),
        ("PA2.GPIO_Label", VCP_TX_LABEL),
        ("PA3.Signal", VCP_RX_SIGNAL),
        ("PA3.GPIO_Label", VCP_RX_LABEL),
        ("PA5.Signal", LED_SIGNAL),
        ("PA5.GPIO_Label", LED_LABEL),
        ("PC13.Signal", BUTTON_SIGNAL),
        ("PC13.GPIO_ModeDefaultEXTI", "GPIO_MODE_IT_FALLING"),
        ("PC14/OSC32_IN.Signal", "RCC_OSC32_IN"),
        ("PC15/OSC32_OUT.Signal", "RCC_OSC32_OUT"),
    ] {
        assert_eq!(entries.get(key), Some(&value), "{key}");
    }
    // UM1724 supplies B1's external pull-up and active-low polarity; the .ioc has no polarity field.
}
