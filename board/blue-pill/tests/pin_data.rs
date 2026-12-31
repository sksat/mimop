//! DS5319 Table 5 and RM0008 §9.3 default routes against CubeMX's LQFP48 data.
use mimop::board_io::BoardSignals;
use mimop_blue_pill::PACKAGE_PINS;
use mimop_stm32f103::{
    af::{self, Signal},
    afio::Afio,
    gpio::PortId::{self, A, B},
    tim::TimId,
    usart::UsartId,
};
use std::collections::BTreeSet;

#[test]
fn lqfp48_bonding_positions_and_default_signals() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../third_party/stm32-open-pin-data/mcu/STM32F103C(8-B)Tx.xml"
    );
    let xml = match std::fs::read_to_string(path) {
        Ok(xml) => xml,
        Err(e)
            if e.kind() == std::io::ErrorKind::NotFound
                && std::env::var("MIMOP_REQUIRE_PIN_DATA").as_deref() != Ok("1") =>
        {
            eprintln!("skipping pin data check: missing {path}");
            return;
        }
        Err(e) => panic!("{path}: {e}"),
    };
    let doc = roxmltree::Document::parse(&xml).unwrap();
    assert_eq!(doc.root_element().attribute("Package"), Some("LQFP48"));
    let mut gpio = BTreeSet::new();
    let mut signals = BTreeSet::new();
    let mut positions = BTreeSet::new();
    for pin in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("Pin"))
    {
        let name = pin.attribute("Name").unwrap().split('-').next().unwrap();
        let pos = pin.attribute("Position").unwrap().parse::<u8>().unwrap();
        positions.insert((name, pos));
        if pin.attribute("Type") == Some("I/O") {
            assert!(gpio.insert(name.to_owned()));
            for sig in pin.children().filter(|n| n.has_tag_name("Signal")) {
                signals.insert((name.to_owned(), sig.attribute("Name").unwrap().to_owned()));
            }
        }
    }
    for &entry in PACKAGE_PINS {
        assert!(positions.contains(&entry), "{entry:?}");
    }

    let board = mimop_blue_pill::BluePill::new();
    let mut functions = BTreeSet::new();
    for (index, port) in ['A', 'B', 'C', 'D'].into_iter().enumerate() {
        for pin in 0..16u8 {
            for function in board.pin_functions(index as u8 * 16 + pin) {
                for signal in function.signals {
                    functions.insert((format!("P{port}{pin}"), signal.into_owned()));
                }
            }
        }
    }
    functions.retain(|(_, signal)| signal != "Analog");
    // CubeMX also lists the EXTI lines that trigger the ADC and the wakeup input.
    let expected: BTreeSet<_> = signals
        .iter()
        .filter(|(_, signal)| !signal.contains("_EXTI") && signal != "SYS_WKUP")
        .cloned()
        .collect();
    assert_eq!(functions, expected);

    use mimop::bus_component::BusSignal::*;
    let mut bus = BTreeSet::new();
    for port in PortId::ALL {
        for pin in 0..16 {
            for (kind, signals, count) in [
                ("SPI", &[Sck, Miso, Mosi][..], 2),
                ("I2C", &[Scl, Sda][..], 2),
            ] {
                for &signal in signals {
                    for n in 1..=count {
                        if af::bus_remap(port, pin, signal, n).is_some() {
                            let name = format!("{kind}{n}_{signal:?}").to_ascii_uppercase();
                            bus.insert((format!("P{port:?}{pin}"), name));
                        }
                    }
                }
            }
        }
    }

    let expected = signals
        .iter()
        .filter(|(_, name)| {
            matches!(
                name.split_once('_'),
                Some(("SPI1" | "SPI2", "SCK" | "MOSI" | "MISO") | ("I2C1" | "I2C2", "SCL" | "SDA"))
            )
        })
        .cloned()
        .collect();
    assert_eq!(bus, expected);
    let afio = Afio::new();
    let mut pads = BTreeSet::new();
    let mut routes = Vec::new();
    for port in PortId::ALL {
        for pin in 0..16 {
            if port.capabilities().pads & (1 << pin) != 0 {
                pads.insert(format!("P{port:?}{pin}"));
            }
            for signal in [Signal::Tx, Signal::Rx] {
                if let Some(id) = af::route(port, pin, signal, &afio) {
                    let suffix = if signal == Signal::Tx { "TX" } else { "RX" };
                    routes.push(((port, pin), format!("USART{}_{suffix}", id.index() + 1)));
                }
            }
        }
    }
    assert_eq!(pads, gpio);
    assert_eq!(routes.len(), 2 * UsartId::ALL.len());
    // CubeMX lists remapped signals too, so pin the reset selection independently.
    for (id, (port, tx)) in UsartId::ALL.into_iter().zip([(A, 9), (A, 2), (B, 10)]) {
        assert_eq!(af::route(port, tx, Signal::Tx, &afio), Some(id));
        assert_eq!(af::route(port, tx + 1, Signal::Rx, &afio), Some(id));
    }
    let defaults = [
        [(A, 8), (A, 9), (A, 10), (A, 11)],
        [(A, 0), (A, 1), (A, 2), (A, 3)],
        [(A, 6), (A, 7), (B, 0), (B, 1)],
        [(B, 6), (B, 7), (B, 8), (B, 9)],
    ];
    for id in TimId::ALL {
        assert_eq!(af::timer_pins(id, &afio), defaults[id.index()]);
        for (ch, pin) in af::timer_pins(id, &afio).into_iter().enumerate() {
            routes.push((pin, format!("TIM{}_CH{}", id.index() + 1, ch + 1)));
        }
    }
    for ch in 0..10 {
        for adc in 1..=2 {
            routes.push((af::adc_pin(ch).unwrap(), format!("ADC{adc}_IN{ch}")));
        }
    }
    for ((port, pin), signal) in routes {
        let route = (format!("P{port:?}{pin}"), signal);
        assert!(signals.contains(&route), "{route:?}");
    }
}
