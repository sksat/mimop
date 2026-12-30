use mimop_stm32h743::mb1364::{FIXED_PINS, HSE_HZ};
use mimop_stm32h743::{Package, gpio::PortId};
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
    if bytes.first() != Some(&b'P') || !matches!(bytes.get(1), Some(b'A'..=b'K')) {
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
    for (mcu, board) in [
        ("STM32H743ZITx", "NUCLEO-H743ZI2_STM32H743ZIT"),
        ("STM32H753ZITx", "NUCLEO-H753ZI_STM32H753ZI"),
    ] {
        check_package(mcu, Package::Lqfp144, Some(board));
    }
    check_package("STM32H753XIHx", Package::Tfbga240, None);
}
fn check_package(mcu: &str, package: Package, board: Option<&str>) {
    let Some(xml) = source(&format!("mcu/{mcu}.xml")) else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let name = match package {
        Package::Lqfp144 => "LQFP144",
        Package::Tfbga240 => "TFBGA240",
    };
    assert_eq!(doc.root_element().attribute("Package"), Some(name));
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
            let letter = (b'A' + port as u8) as char;
            (0..16)
                .filter(move |pin| package.pads(port) & (1 << pin) != 0)
                .map(move |pin| format!("P{letter}{pin}"))
        })
        .collect();
    assert_eq!(bonded, expected);
    let names: BTreeSet<_> = pins.iter().filter_map(|p| p.attribute("Name")).collect();
    for pad in ["PA0", "PA1", "PC2", "PC3"] {
        let both = package == Package::Tfbga240;
        assert_eq!(names.contains(pad), both || pad.starts_with("PA"), "{pad}");
        assert_eq!(
            names.contains(format!("{pad}_C").as_str()),
            both || pad.starts_with("PC"),
            "{pad}_C"
        );
    }
    let Some(board) = board else { return };
    let Some(ioc) = source(&format!("boards/G73_Nucleo_{board}_Board_AllConfig.ioc")) else {
        return;
    };
    let entries: BTreeMap<_, _> = ioc.lines().filter_map(|l| l.split_once('=')).collect();
    assert_eq!(entries["Mcu.UserName"], mcu);
    assert_eq!(entries["Mcu.Package"], "LQFP144");
    assert_eq!(entries["RCC.HSE_VALUE"].parse::<u32>().unwrap(), HSE_HZ);
    assert_eq!(
        entries[r"PH0-OSC_IN\ (PH0).Mode"],
        "HSE-External-Clock-Source"
    );
    for key in [
        r"PC14-OSC32_IN\ (OSC32_IN).Mode",
        r"PC15-OSC32_OUT\ (OSC32_OUT).Mode",
    ] {
        assert_eq!(entries[key], "LSE-External-Oscillator");
    }
    for &(gpio, position, signal, label) in FIXED_PINS {
        let p = pins
            .iter()
            .find(|p| p.attribute("Name") == Some(gpio))
            .unwrap();
        assert_eq!(
            p.attribute("Position").unwrap().parse::<u8>().unwrap(),
            position
        );
        assert_eq!(entries[format!("{gpio}.Signal").as_str()], signal);
        assert_eq!(entries[format!("{gpio}.GPIO_Label").as_str()], label);
        let function = if signal.starts_with("GPIO_") {
            "GPIO"
        } else {
            signal
        };
        assert!(p.children().any(|s| s.attribute("Name") == Some(function)));
    }
}

#[test]
fn spi_nss_routes_match_package_and_alternate_functions() {
    use mimop_stm32h743::spi::NSS_PINS;
    let Some(xml) = source("mcu/STM32H743ZITx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let mut expected = BTreeSet::new();
    for pin in doc.descendants().filter(|p| p.has_tag_name("Pin")) {
        for signal in pin.children().filter_map(|s| s.attribute("Name")) {
            if signal.starts_with("SPI") && signal.ends_with("_NSS") {
                expected.insert((
                    gpio_name(pin.attribute("Name").unwrap()).unwrap(),
                    signal.to_owned(),
                ));
            }
        }
    }
    // The package XML omits AF numbers. The stm32h7xx-hal submodule lists them per HCS pin.
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../third_party/stm32h7xx-hal");
    let path = root.join("src/spi.rs");
    let hal = match fs::read_to_string(&path) {
        Ok(contents) => Some(contents),
        Err(error)
            if error.kind() == std::io::ErrorKind::NotFound
                && !root.join(".git").exists()
                && !root.join("Cargo.toml").exists() =>
        {
            None
        }
        Err(error) => panic!("{}: {error}", path.display()),
    };
    for &(port, pin, af, id) in NSS_PINS {
        let pad = format!("P{}{pin}", (b'A' + port as u8) as char);
        let spi = id.name();
        assert!(
            expected.remove(&(pad.clone(), format!("{spi}_NSS"))),
            "{spi} {pad}"
        );
        let Some(hal) = &hal else { continue };
        let hcs = hal
            .split_once(&format!("\n    {spi}:"))
            .unwrap()
            .1
            .split_once("HCS: [")
            .unwrap()
            .1
            .split_once("\n        ]")
            .unwrap()
            .0;
        assert!(
            hcs.contains(&format!("gpio::{pad}<Alternate<{af}>>")),
            "{spi} {pad} AF{af}"
        );
    }
    assert!(expected.is_empty(), "missing NSS routes {expected:?}");
}

#[test]
fn bus_signals_and_af_numbers_match_xml() {
    let Some(xml) = source("mcu/STM32H743ZITx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    let modes = source("mcu/IP/GPIO-STM32H747_gpio_v1_0_Modes.xml").unwrap();
    let modes = Document::parse(&modes).unwrap();
    let mut afs = BTreeMap::new();
    for pin in modes.descendants().filter(|p| p.has_tag_name("GPIO_Pin")) {
        let Some(pad) = gpio_name(pin.attribute("Name").unwrap()) else {
            continue;
        };
        for sig in pin.children().filter(|s| s.has_tag_name("PinSignal")) {
            if let Some(value) = sig
                .descendants()
                .find(|v| v.has_tag_name("PossibleValue"))
                .and_then(|v| v.text())
                .and_then(|s| s.strip_prefix("GPIO_AF"))
            {
                afs.insert(
                    (pad.clone(), sig.attribute("Name").unwrap()),
                    value.split('_').next().unwrap().parse::<u32>().unwrap(),
                );
            }
        }
    }
    let pads = mimop_stm32h743::mb1364::RMII;
    for ((port, n), name) in [
        (pads.ref_clk, "ETH_REF_CLK"),
        (pads.mdio[0], "ETH_MDIO"),
        (pads.mdio[1], "ETH_MDC"),
        (pads.tx[0], "ETH_TX_EN"),
        (pads.tx[1], "ETH_TXD0"),
        (pads.tx[2], "ETH_TXD1"),
        (pads.rx[0], "ETH_CRS_DV"),
        (pads.rx[1], "ETH_RXD0"),
        (pads.rx[2], "ETH_RXD1"),
    ] {
        let pad = format!("P{port:?}{n}");
        assert!(doc.descendants().any(|p| p.has_tag_name("Pin")
            && p.attribute("Name").and_then(gpio_name).as_ref() == Some(&pad)
            && p.children().any(|s| s.attribute("Name") == Some(name))));
        assert_eq!(afs[&(pad, name)], 11);
    }
    let mut expected = BTreeSet::new();
    for pin in doc.descendants().filter(|p| p.has_tag_name("Pin")) {
        for name in pin.children().filter_map(|s| s.attribute("Name")) {
            if (name.starts_with("SPI")
                && matches!(name.split_once('_'), Some((_, "SCK" | "MISO" | "MOSI"))))
                || matches!(name.split_once('_'), Some((_, "CTS" | "RTS")))
                || (name.starts_with("I2C")
                    && matches!(name.split_once('_'), Some((_, "SCL" | "SDA"))))
            {
                let pad = gpio_name(pin.attribute("Name").unwrap()).unwrap();
                expected.insert((pad.clone(), name.to_owned(), afs[&(pad, name)]));
            }
        }
    }

    use mimop_core::bus_component::BusSignal::*;
    let mut bus = BTreeSet::new();
    use mimop_stm32h743::usart::{CTS_PINS, RTS_PINS};
    for (signal, pins) in [("CTS", CTS_PINS), ("RTS", RTS_PINS)] {
        for &(port, pin, af, id) in pins {
            bus.insert((
                format!("P{port:?}{pin}"),
                format!("{id:?}_{signal}").to_ascii_uppercase(),
                af,
            ));
        }
    }
    for port in PortId::ALL {
        for pin in 0..16 {
            for (kind, signals, count) in [
                ("SPI", &[Sck, Miso, Mosi][..], 6),
                ("I2C", &[Scl, Sda][..], 4),
            ] {
                for &signal in signals {
                    for n in 1..=count {
                        if let Some(af) = mimop_stm32h743::af::bus_af(port, pin, signal, n) {
                            let name = format!("{kind}{n}_{signal:?}").to_ascii_uppercase();
                            bus.insert((format!("P{port:?}{pin}"), name, af));
                        }
                    }
                }
            }
        }
    }
    assert_eq!(bus, expected);

    let Some(xml) = source("mcu/STM32H753XIHx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    for (name, pads) in ["CLK", "BK1_NCS", "BK1_IO0", "BK1_IO1", "BK1_IO2", "BK1_IO3"]
        .into_iter()
        .zip(mimop_stm32h743::af::QUADSPI)
    {
        let signal = format!("QUADSPI_{name}");
        let expected: BTreeSet<_> = doc
            .descendants()
            .filter(|n| n.has_tag_name("Signal") && n.attribute("Name") == Some(signal.as_str()))
            .filter_map(|n| gpio_name(n.parent()?.attribute("Name")?))
            .collect();
        let actual: BTreeSet<_> = pads
            .iter()
            .map(|(p, i, af)| {
                let pad = format!("P{p:?}{i}");
                assert_eq!(afs[&(pad.clone(), signal.as_str())], *af);
                pad
            })
            .collect();
        assert_eq!(actual, expected, "{signal}");
    }
}

#[test]
fn analog_package_pins_match_positive_inputs() {
    use mimop_stm32h743::adc::Pad::*;
    for mcu in ["STM32H743ZITx", "STM32H753ZITx"] {
        let Some(xml) = source(&format!("mcu/{mcu}.xml")) else {
            return;
        };
        let doc = Document::parse(&xml).unwrap();
        let mut expected = BTreeMap::new();
        for pin in doc.descendants().filter(|p| p.has_tag_name("Pin")) {
            let name = pin.attribute("Name").unwrap();
            for signal in pin.children().filter_map(|s| s.attribute("Name")) {
                let channel = match signal {
                    "ADC3_INP0" => 12,
                    "ADC3_INP1" => 13,
                    "ADC2_INP2" => 30,
                    "ADC2_INP6" => 31,
                    _ if signal.starts_with("ADC1_INP") => signal[8..].parse::<u8>().unwrap(),
                    _ if signal.starts_with("ADC3_INP") => {
                        let n = signal[8..].parse::<u8>().unwrap();
                        if n > 9 {
                            continue;
                        }
                        20 + n
                    }
                    _ => continue,
                };
                assert!(expected.insert(channel, name.to_owned()).is_none());
            }
        }
        let actual: BTreeMap<_, _> = mimop_stm32h743::mb1364::ADC_PADS
            .iter()
            .map(|&(ch, pad)| {
                let name = match pad {
                    Pc2C => "PC2_C".into(),
                    Pc3C => "PC3_C".into(),
                    _ => format!("{pad:?}").to_ascii_uppercase(),
                };
                (ch, name)
            })
            .collect();
        assert_eq!(actual, expected, "{mcu}");
    }
}
