use mimop_nucleo_l476rg::{
    BUTTON_PIN, BUTTON_SIGNAL, FIXED_PINS, LED_LABEL, LED_PIN, LED_SIGNAL, MCU_PACKAGE,
    MCU_USER_NAME, VCP_RX_LABEL, VCP_RX_PIN, VCP_RX_SIGNAL, VCP_TX_LABEL, VCP_TX_PIN,
    VCP_TX_SIGNAL,
};
use mimop_stm32l476::{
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
                && std::env::var_os("MIMOP_REQUIRE_PIN_DATA").as_deref()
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
    for (id, tx, rx, _) in af::SERIAL {
        for ((port, pin), suffix) in [(tx, "TX"), (rx, "RX")] {
            let pad = format!("P{}{pin}", port.letter());
            let signal = format!("{}_{suffix}", id.name());
            assert!(signals[&pad].contains(&signal), "{pad} lacks {signal}");
        }
    }
    for &(port, pin, _, id, ch) in af::TIMERS {
        let pad = format!("P{}{pin}", port.letter());
        let signal = timer_signal(id.number(), ch);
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

#[test]
fn lqfp64_bonding() {
    let Some(xml) = source("mcu/STM32L476R(C-E-G)Tx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let mut pads = [0u16; 8];
    for node in doc.descendants().filter(|n| n.has_tag_name("Pin")) {
        let name = node.attribute("Name").unwrap();
        if let Some(pin) = name.strip_prefix('P') {
            let number = pin[1..]
                .split([' ', '-'])
                .next()
                .unwrap()
                .parse::<usize>()
                .unwrap();
            pads[(pin.as_bytes()[0] - b'A') as usize] |= 1 << number;
        }
    }
    assert_eq!(PortId::ALL.map(|id| id.capabilities().pads), pads);
}

#[test]
fn timer_and_serial_muxes_match_package() {
    use mimop_stm32l476::af::{SERIAL, TIMERS};
    let Some(xml) = source("mcu/STM32L476R(C-E-G)Tx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let mut signals = vec![];
    for pin in doc.descendants().filter(|n| n.has_tag_name("Pin")) {
        let pad = pin
            .attribute("Name")
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap();
        for signal in pin.children().filter(|n| n.has_tag_name("Signal")) {
            let name = signal.attribute("Name").unwrap();
            if let Some((id, role)) = name.split_once('_')
                && (matches!(
                    id,
                    "TIM1"
                        | "TIM2"
                        | "TIM3"
                        | "TIM4"
                        | "TIM5"
                        | "TIM8"
                        | "TIM15"
                        | "TIM16"
                        | "TIM17"
                ) && matches!(
                    role,
                    "CH1" | "CH2" | "CH3" | "CH4" | "CH1N" | "CH2N" | "CH3N"
                ) || matches!(
                    id,
                    "USART1" | "USART2" | "USART3" | "UART4" | "UART5" | "LPUART1"
                ) && matches!(role, "TX" | "RX"))
            {
                signals.push(format!("{pad} {name}"));
            }
        }
    }
    let version = doc
        .descendants()
        .find(|n| n.has_tag_name("IP") && n.attribute("Name") == Some("GPIO"))
        .unwrap()
        .attribute("Version")
        .unwrap();
    let modes = source(&format!("mcu/IP/GPIO-{version}_Modes.xml")).unwrap();
    let gpio = Document::parse(&modes).unwrap();
    let mut mapped = vec![];
    for &(p, pin, af, id, ch) in TIMERS {
        let pad = format!("P{}{pin}", p.letter());
        let signal = timer_signal(id.number(), ch);
        let expected = format!("GPIO_AF{af}_TIM{}", id.number());
        let pin_node = gpio
            .descendants()
            .find(|n| {
                n.has_tag_name("GPIO_Pin")
                    && n.attribute("Name").and_then(gpio_name).as_ref() == Some(&pad)
            })
            .unwrap();
        assert!(
            pin_node.children().any(|n| n.has_tag_name("PinSignal")
                && n.attribute("Name") == Some(&signal)
                && n.descendants()
                    .any(|v| v.has_tag_name("PossibleValue") && v.text() == Some(&expected))),
            "{pad} {signal} {expected}"
        );
        mapped.push(format!("{pad} {signal}"));
    }
    for (id, (p, tx), (q, rx), _) in SERIAL {
        mapped.push(format!("P{}{tx} {}_TX", p.letter(), id.name()));
        mapped.push(format!("P{}{rx} {}_RX", q.letter(), id.name()));
    }
    mapped.sort();
    signals.sort();
    assert_eq!(mapped, signals);
}

#[test]
fn adc_inputs_match_package() {
    let Some(xml) = source("mcu/STM32L476R(C-E-G)Tx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let mut actual = BTreeMap::new();
    for pin in doc.descendants().filter(|n| n.has_tag_name("Pin")) {
        for signal in pin.children().filter_map(|n| n.attribute("Name")) {
            if let Some((adc, ch)) = signal.strip_prefix("ADC").and_then(|s| s.split_once("_IN")) {
                for id in adc.chars() {
                    actual.insert(
                        (id.to_digit(10).unwrap() as usize, ch.parse::<u8>().unwrap()),
                        gpio_name(pin.attribute("Name").unwrap()).unwrap(),
                    );
                }
            }
        }
    }
    let mut expected = BTreeMap::new();
    for id in 1..=3 {
        for ch in 0..=18 {
            if let Some((port, pin)) = mimop_stm32l476::adc::pad(id, ch) {
                expected.insert((id, ch), format!("P{port:?}{pin}"));
            }
        }
    }
    assert_eq!(actual, expected);
}

#[test]
fn bus_alternate_functions_match_package() {
    use mimop::bus_component::BusSignal::*;
    let Some(package) = source("mcu/STM32L476R(C-E-G)Tx.xml") else {
        return;
    };
    let Some(modes) = source("mcu/IP/GPIO-STM32L47x_gpio_v1_0_Modes.xml") else {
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
                Some(("SPI1" | "SPI2" | "SPI3", "SCK" | "MOSI" | "MISO"))
                    | Some(("I2C1" | "I2C2" | "I2C3", "SCL" | "SDA"))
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
                for id in 1..=3 {
                    if let Some(af) = mimop_stm32l476::af::bus_af(port, pin, signal, id) {
                        assert!(bonded.contains(gpio.as_str()), "unbonded bus pad {gpio}");
                        model.insert((gpio.clone(), format!("{bus}{id}_{name}"), af));
                    }
                }
            }
        }
    }
    assert_eq!(model, xml);
}

/// Name of a timer output: 0..=3 is CH1 to CH4, 4..=6 is CH1N to CH3N.
fn timer_signal(timer: impl std::fmt::Display, channel: usize) -> String {
    match channel {
        0..=3 => format!("TIM{timer}_CH{}", channel + 1),
        _ => format!("TIM{timer}_CH{}N", channel - 3),
    }
}
