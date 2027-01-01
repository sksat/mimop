use roxmltree::Document;
use std::{collections::BTreeSet, fs, path::PathBuf};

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

fn pad<'a>(node: roxmltree::Node<'a, '_>) -> &'a str {
    node.attribute("Name")
        .unwrap()
        .split('-')
        .next()
        .unwrap()
        .trim()
}

#[test]
fn alternate_functions_match_die_and_package() {
    use mimop::bus_component::BusSignal::*;
    let Some(package) = source(PACKAGE) else {
        return;
    };
    let Some(modes) = source(MODES) else {
        return;
    };
    let package = Document::parse(&package).unwrap();
    assert_eq!(package.root_element().attribute("Package"), Some("LQFP64"));
    let bonded: BTreeSet<_> = package
        .descendants()
        .filter(|n| n.has_tag_name("Pin") && n.attribute("Type") == Some("I/O"))
        .map(pad)
        .collect();
    assert_eq!(bonded.len(), 50);

    let modes = Document::parse(&modes).unwrap();
    let mut xml = BTreeSet::new();
    for pin in modes.descendants().filter(|n| n.has_tag_name("GPIO_Pin")) {
        for signal in pin.children().filter(|n| n.has_tag_name("PinSignal")) {
            let name = signal.attribute("Name").unwrap();
            if !matches!(
                name.split_once('_'),
                Some((
                    "SPI1" | "SPI2" | "SPI3" | "SPI4" | "SPI5",
                    "SCK" | "MOSI" | "MISO"
                )) | Some(("I2C1" | "I2C2" | "I2C3", "SCL" | "SDA"))
                    | Some((
                        "USART1" | "USART2" | "USART3" | "UART4" | "UART5" | "USART6",
                        "TX" | "RX"
                    ))
                    | Some((
                        "TIM1" | "TIM2" | "TIM3" | "TIM4" | "TIM5" | "TIM9" | "TIM10" | "TIM11" | "TIM8" | "TIM12" | "TIM13" | "TIM14",
                        "CH1" | "CH2" | "CH3" | "CH4" | "CH1N" | "CH2N" | "CH3N"
                    ))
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
            xml.insert((pad(pin).to_owned(), name.to_owned(), af));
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
                for id in 1..=5 {
                    if let Some(af) = Chip::bus_af(port, pin, signal, id) {
                        assert!(bonded.contains(gpio.as_str()), "unbonded bus pad {gpio}");
                        model.insert((gpio.clone(), format!("{bus}{id}_{name}"), af));
                    }
                }
            }
            for (signal, direction) in [(Signal::Tx, "TX"), (Signal::Rx, "RX")] {
                for af in 0..16 {
                    if let Some(id) = Chip::usart_at(port, pin, signal, af) {
                        let name =
                            ["USART1", "USART2", "USART6", "USART3", "UART4", "UART5"][id.index()];
                        model.insert((gpio.clone(), format!("{name}_{direction}"), af));
                    }
                }
            }
            for af in 0..16 {
                if let Some((id, ch)) = Chip::timer_route(port, pin, af) {
                    let n = [1, 2, 3, 4, 5, 9, 10, 11, 6, 7, 8, 12, 13, 14][id.index()];
                    model.insert((gpio.clone(), timer_signal(n, ch), af));
                }
            }
        }
    }
    // The shared die tables also include routes on unbonded pads.
    if let Some(route) = model.difference(&xml).next() {
        panic!("invalid die route {route:?}");
    }
    for route in xml.difference(&model) {
        assert!(
            !bonded.contains(route.0.as_str()),
            "missing package route {route:?}"
        );
    }
}

/// Name of a timer output: 0..=3 is CH1 to CH4, 4..=6 is CH1N to CH3N.
fn timer_signal(timer: impl std::fmt::Display, channel: usize) -> String {
    match channel {
        0..=3 => format!("TIM{timer}_CH{}", channel + 1),
        _ => format!("TIM{timer}_CH{}N", channel - 3),
    }
}
