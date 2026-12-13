use essiun_nucleo_h743zi2::{FIXED_PINS, HSE_HZ};
use essiun_stm32h743::gpio::{GpioPortInstance, PortId};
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
    if bytes.first() != Some(&b'P') || !matches!(bytes.get(1), Some(b'A'..=b'H')) {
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
    let Some(xml) = source("mcu/STM32H743ZITx.xml") else {
        return;
    };
    let doc = Document::parse(&xml).unwrap();
    assert_eq!(doc.root_element().attribute("Package"), Some("LQFP144"));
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
                .filter(move |pin| port.capabilities().pads & (1 << pin) != 0)
                .map(move |pin| format!("P{letter}{pin}"))
        })
        .collect();
    assert_eq!(bonded, expected);
    let Some(ioc) = source("boards/G73_Nucleo_NUCLEO-H743ZI2_STM32H743ZIT_Board_AllConfig.ioc")
    else {
        return;
    };
    let entries: BTreeMap<_, _> = ioc.lines().filter_map(|l| l.split_once('=')).collect();
    assert_eq!(entries["Mcu.UserName"], "STM32H743ZITx");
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
