use essiun_core::board_io::BoardSignals;
use essiun_nucleo_f446re::NucleoF446reSystem;
use essiun_stm32f446::{Stm32f446, af::Signal, chip::F4Chip, gpio::PortId};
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

fn pad<'a>(node: roxmltree::Node<'a, '_>) -> &'a str {
    node.attribute("Name").unwrap().split('-').next().unwrap()
}

#[test]
fn alternate_functions_match_die_and_package() {
    let Some(package) = source("mcu/STM32F446R(C-E)Tx.xml") else {
        return;
    };
    let Some(modes) = source("mcu/IP/GPIO-STM32F446_gpio_v1_0_Modes.xml") else {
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
            // Only main capture/compare channels and asynchronous data pins are routed.
            if !matches!(
                name.split_once('_'),
                Some(("USART1" | "USART2" | "USART6", "TX" | "RX"))
                    | Some((
                        "TIM1" | "TIM2" | "TIM3" | "TIM4" | "TIM5" | "TIM9" | "TIM10" | "TIM11",
                        "CH1" | "CH2" | "CH3" | "CH4"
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
            for (signal, direction) in [(Signal::Tx, "TX"), (Signal::Rx, "RX")] {
                if let Some((id, af)) = Stm32f446::usart_route(port, pin, signal) {
                    let n = [1, 2, 6][id.index()];
                    model.insert((gpio.clone(), format!("USART{n}_{direction}"), af));
                }
            }
            for af in 0..16 {
                if let Some((id, ch)) = Stm32f446::timer_route(port, pin, af) {
                    let n = [1, 2, 3, 4, 5, 9, 10, 11][id.index()];
                    model.insert((gpio.clone(), format!("TIM{n}_CH{}", ch + 1), af));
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

#[test]
fn nucleo_ioc_matches_board_wiring() {
    let Some(ioc) = source("boards/A42_Nucleo_NUCLEO-F446RE_STM32F446RE_Board_AllConfig.ioc")
    else {
        return;
    };
    let entries: BTreeMap<_, _> = ioc
        .lines()
        .filter_map(|line| line.split_once('='))
        .collect();
    let board = NucleoF446reSystem::new();
    for (alias, label, signal) in [
        ("LD2", "LD2 [Green Led]", "GPIO_Output"),
        ("B1", "B1 [Blue PushButton]", "GPXTI13"),
        ("VCP_TX", "USART_TX", "USART2_TX"),
        ("VCP_RX", "USART_RX", "USART2_RX"),
    ] {
        let gpio = board.pin_label(board.pin_by_name(alias).unwrap());
        assert_eq!(entries[format!("{gpio}.GPIO_Label").as_str()], label);
        assert_eq!(entries[format!("{gpio}.Signal").as_str()], signal);
    }
}
