use essiun_nucleo_g071rb::{
    BUTTON_PIN, BUTTON_SIGNAL, FIXED_PINS, LED_LABEL, LED_PIN, LED_SIGNAL, MCU_PACKAGE,
    MCU_USER_NAME, VCP_RX_LABEL, VCP_RX_PIN, VCP_RX_SIGNAL, VCP_TX_LABEL, VCP_TX_PIN,
    VCP_TX_SIGNAL,
};
use essiun_stm32g071::{
    bus::Stm32g071Bus,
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
        || !matches!(bytes.get(1), Some(b'A' | b'B' | b'C' | b'D' | b'F'))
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
    let Some(xml) = source("mcu/STM32G071R(6-8-B)Tx.xml") else {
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
            let letter = match port {
                PortId::A => 'A',
                PortId::B => 'B',
                PortId::C => 'C',
                PortId::D => 'D',
                PortId::F => 'F',
            };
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
    let Some(xml) = source("mcu/STM32G071R(6-8-B)Tx.xml") else {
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
    for (gpio, signal) in Stm32g071Bus::default_af_routes() {
        assert!(
            signals
                .get(gpio.as_str())
                .is_some_and(|s| s.contains(signal.as_str())),
            "{gpio} lacks {signal}"
        );
    }
}

#[test]
fn adc_channel_pads_follow_pinned_xml() {
    let Some(xml) = source("mcu/STM32G071R(6-8-B)Tx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let actual: BTreeMap<_, _> = doc
        .descendants()
        .filter(|n| n.has_tag_name("Pin"))
        .filter_map(|pin| {
            let gpio = gpio_name(pin.attribute("Name")?)?;
            let signal = pin.children().find(|n| {
                n.has_tag_name("Signal")
                    && n.attribute("Name")
                        .is_some_and(|s| s.starts_with("ADC1_IN"))
            })?;
            let channel = signal
                .attribute("Name")?
                .trim_start_matches("ADC1_IN")
                .parse::<u8>()
                .ok()?;
            Some((channel, gpio))
        })
        .collect();
    let expected = [
        (0, "PA0"),
        (1, "PA1"),
        (2, "PA2"),
        (3, "PA3"),
        (4, "PA4"),
        (5, "PA5"),
        (6, "PA6"),
        (7, "PA7"),
        (8, "PB0"),
        (9, "PB1"),
        (10, "PB2"),
        (11, "PB10"),
        (15, "PB11"),
        (16, "PB12"),
        (17, "PC4"),
        (18, "PC5"),
    ]
    .into_iter()
    .map(|(ch, pad)| (ch, pad.to_owned()))
    .collect();
    assert_eq!(actual, expected);
}

#[test]
fn nucleo_ioc_matches_board_wiring() {
    let Some(ioc) = source("boards/M01_Nucleo_NUCLEO-G071RB_STM32G071RB_Board_AllConfig.ioc")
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
    ] {
        assert_eq!(entries.get(key), Some(&value), "{key}");
    }
    // UM2324 supplies B1's external pull-up and active-low polarity; the .ioc has no polarity field.
}

#[test]
fn bus_alternate_functions_match_package() {
    use essiun_core::bus_device::BusSignal::*;
    let Some(package) = source("mcu/STM32G071R(6-8-B)Tx.xml") else {
        return;
    };
    let Some(modes) = source("mcu/IP/GPIO-STM32G07x_gpio_v1_0_Modes.xml") else {
        return;
    };
    let package = Document::parse(&package).unwrap();
    assert_eq!(package.root_element().attribute("Package"), Some("LQFP64"));
    let bonded: BTreeSet<_> = package
        .descendants()
        .filter(|n| n.has_tag_name("Pin"))
        .filter_map(|n| gpio_name(n.attribute("Name")?))
        .collect();

    let modes = Document::parse(&modes).unwrap();
    let mut xml = BTreeSet::new();
    for pin in modes.descendants().filter(|n| n.has_tag_name("GPIO_Pin")) {
        let Some(gpio) = gpio_name(pin.attribute("Name").unwrap()) else {
            continue;
        };
        if !bonded.contains(&gpio) {
            continue;
        }
        for signal in pin.children().filter(|n| n.has_tag_name("PinSignal")) {
            let name = signal.attribute("Name").unwrap();
            if !matches!(
                name.split_once('_'),
                Some(("SPI1" | "SPI2", "SCK" | "MOSI" | "MISO"))
                    | Some(("I2C1" | "I2C2", "SCL" | "SDA"))
            ) {
                continue;
            }
            let value = signal
                .descendants()
                .find(|n| n.has_tag_name("PossibleValue"))
                .unwrap()
                .text()
                .unwrap();
            let af = value
                .strip_prefix("GPIO_AF")
                .unwrap()
                .split_once('_')
                .unwrap()
                .0
                .parse::<u32>()
                .unwrap();
            xml.insert((gpio.clone(), name.to_owned(), af));
        }
    }
    let mut model = BTreeSet::new();
    for port in PortId::ALL {
        for pin in 0..16 {
            let gpio = format!("P{port:?}{pin}");
            for (signal, bus, name) in [
                (Sck, "SPI", "SCK"),
                (Mosi, "SPI", "MOSI"),
                (Miso, "SPI", "MISO"),
                (Scl, "I2C", "SCL"),
                (Sda, "I2C", "SDA"),
            ] {
                for id in 1..=2 {
                    if let Some(af) = essiun_stm32g071::af::bus_af(port, pin, signal, id) {
                        assert!(bonded.contains(gpio.as_str()), "unbonded bus pad {gpio}");
                        model.insert((gpio.clone(), format!("{bus}{id}_{name}"), af));
                    }
                }
            }
        }
    }
    assert_eq!(model, xml);
}
