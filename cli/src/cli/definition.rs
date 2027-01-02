use super::{Arc, Factory};
use mimop::components::spi_nor::FlashChip;
use mimop::components::ws2812::{PixelConfig, Strip};
use mimop::definition::{BoardConfig, Definition};
use std::{
    path::Path,
    sync::{OnceLock, RwLock},
};

type Installed = (Arc<BoardConfig>, Factory);
static FILES: RwLock<Vec<&'static Installed>> = RwLock::new(Vec::new());

/// The boards that were read from files, one for each ID.
pub(super) fn installed() -> Vec<&'static Installed> {
    FILES.read().unwrap().clone()
}
pub(super) fn find(id: &str) -> Option<&'static Installed> {
    installed().into_iter().find(|(c, _)| c.id == id)
}

pub(crate) fn unknown_state(id: &str) -> String {
    if let Some((name, digest)) = id.rsplit_once('-')
        && digest.len() == 64
        && digest.bytes().all(|c| c.is_ascii_hexdigit())
    {
        return format!("use --board with the original definition of '{name}'");
    }
    format!("state file has unknown board '{id}'")
}

pub(crate) fn install(path: &Path) -> Result<&'static str, String> {
    let (config, factory) = read(path)?;
    if super::RUNNER
        .get()
        .is_some_and(|c| c.boards.contains_key(config.id))
    {
        return Err(format!("{}: board name already registered", config.id));
    }
    let id = config.id;
    let mut files = FILES.write().unwrap();
    match files.iter().find(|(c, _)| c.id == id) {
        Some((other, _)) if other.state_id != config.state_id => {
            Err(format!("{}: another board is named '{id}'", path.display()))
        }
        Some(_) => Ok(id),
        None => {
            files.push(Box::leak(Box::new((config, factory))));
            Ok(id)
        }
    }
}

pub(super) fn read(path: &Path) -> Result<(Arc<BoardConfig>, Factory), String> {
    use std::io::Read;
    let file = path.display().to_string();
    let mut source = String::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(512 * 1024 + 1).read_to_string(&mut source))
        .map_err(|e| format!("{file}: {e}"))?;
    load(&file, &source)
}

fn load(file: &str, source: &str) -> Result<(Arc<BoardConfig>, Factory), String> {
    let b = Definition::parse(file, source, crate::chips::CHIPS)?;
    let config = Arc::new(resolve(&b, source).map_err(|e| format!("{file}: {e}"))?);
    macro_rules! factory {
        ($board:ty) => {{
            let cli = config.clone();
            let web = config.clone();
            Factory {
                cli: Box::new(move || Box::new(<$board>::new().configured(cli.clone()))),
                web: Box::new(move || Box::new(<$board>::new().configured(web.clone()))),
                view: None,
                variants: None,
            }
        }};
    }
    let mut factory = match config.mcu {
        "rp2040" => factory!(mimop_pico::Pico),
        "rp2350" => factory!(mimop_pico2::Pico2),
        "atmega328p" => factory!(mimop_arduino_uno::ArduinoUno),
        _ => unreachable!(),
    };
    if b.look.is_some() {
        let view = b
            .into_view()
            .and_then(|v| mimop::board_view::validate(v, (factory.web)().as_ref()))
            .map_err(|e| format!("{file}: {e}"))?;
        factory.view = Some(view);
    }
    Ok((config, factory))
}

// Board and state IDs are static in the host API. Intern only the two short strings.
fn intern(value: String) -> &'static str {
    use std::{collections::HashSet, sync::Mutex};
    static IDS: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut ids = IDS.get_or_init(Default::default).lock().unwrap();
    if let Some(id) = ids.get(value.as_str()) {
        return id;
    }
    let id: &'static str = value.leak();
    ids.insert(id);
    id
}

fn resolve(b: &Definition, source: &str) -> Result<BoardConfig, String> {
    let e = b.electrical.as_ref().ok_or("missing electrical")?;
    let id = b.identity.id.as_deref().unwrap();
    if !id
        .bytes()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || crate::boards::BUILTINS.contains(&id)
        || id == "bluepill"
    {
        return Err("identity.id: choose a unique board name".into());
    }
    if b.identity.state_id.is_some() {
        return Err("identity.state_id is reserved for built-in boards".into());
    }
    let mcu = b.identity.mcu.as_deref().unwrap();
    let hz = match mcu {
        "rp2040" | "rp2350" => 12_000_000,
        "atmega328p" => 16_000_000,
        _ => {
            return Err(format!(
                "identity.mcu: unsupported {mcu}, choose rp2040, rp2350 or atmega328p"
            ));
        }
    };
    if e.clocks.as_ref().is_some_and(|c| c.external_hz != hz) {
        return Err(format!("clocks.external_hz: expected {hz}"));
    }
    let flash = match &e.flash {
        None => None,
        Some(f) if mcu == "atmega328p" => {
            if f.bytes != 32_768 || f.jedec.is_some() {
                return Err("flash: the ATmega328P has 32768 bytes and no JEDEC ID".into());
            }
            None
        }
        Some(f) => {
            // The XIP window of the chip ends at 16 MiB.
            if !f.bytes.is_power_of_two() || !(1 << 16..=1 << 24).contains(&f.bytes) {
                return Err("flash.bytes: choose a power of two from 64 KiB to 16 MiB".into());
            }
            let mut chip = FlashChip::winbond(f.bytes as usize);
            if let Some(jedec) = f.jedec {
                if jedec[2] != chip.jedec[2] {
                    return Err(format!(
                        "flash.jedec: the last byte is {} for {} bytes",
                        chip.jedec[2], f.bytes
                    ));
                }
                chip.jedec = jedec;
            }
            Some(chip)
        }
    };
    if e.buttons.len() > 4 {
        return Err("buttons: at most four switches".into());
    }
    if e.usb.is_some() && mcu == "atmega328p" {
        return Err("usb: ATmega328P has no USB controller".into());
    }
    let vbus = e
        .usb
        .as_ref()
        .and_then(|u| u.vbus.as_ref())
        .and_then(|v| b.pin(v));
    if vbus.is_some() && !mcu.starts_with("rp") {
        return Err("usb.vbus requires an RP board".into());
    }
    if let Some(s) = &e.serial_bridge
        && (mcu != "atmega328p"
            || s.peripheral != "USART0"
            || b.pin(&s.tx) != Some(16)
            || b.pin(&s.rx) != Some(15))
    {
        return Err("serial_bridge: only USART0 on PD1/PD0 is supported".into());
    }
    let mut buttons = std::array::from_fn(|_| None);
    let mut used = std::collections::HashSet::new();
    for (slot, switch) in buttons.iter_mut().zip(&e.buttons) {
        let gpio = b.pin(&switch.signal).unwrap();
        if switch.pull != "none" {
            return Err(format!(
                "buttons.{}.pull: use none and configure the MCU pull",
                switch.name
            ));
        }
        if ["reset", "bootsel", "run", "3v3_en"]
            .iter()
            .any(|n| switch.name.eq_ignore_ascii_case(n))
            || !used.insert(gpio)
            || vbus == Some(gpio)
        {
            return Err(format!(
                "buttons.{}: reserved name or shared input",
                switch.name
            ));
        }
        *slot = Some(mimop::definition::ButtonConfig {
            name: switch.name.clone(),
            gpio,
            pressed_low: switch.pressed_low,
        });
    }
    let mut names = vec![];
    for s in &e.signals {
        for n in std::iter::once(&s.label).chain(&s.aliases) {
            if mimop::board_io::default_pin_by_name(n).is_some_and(|p| p != s.gpio) {
                return Err(format!("signals.{n}: conflicting GPIO"));
            }
            names.push((n.clone(), s.gpio));
        }
    }
    let leds: Vec<_> = e
        .leds
        .iter()
        .map(|l| (b.pin(&l.signal).unwrap(), l.active_low))
        .collect();
    match leds.as_slice() {
        [] | [_] => (),
        [(_, true), (_, true), (_, true)] if mcu == "rp2040" => (),
        _ => return Err("leds: use one LED or three active-low RP2040 channels".into()),
    };
    let pixel = e.pixel.as_ref().map(|p| PixelConfig {
        data: b.pin(&p.data).unwrap(),
        power: p.power.as_ref().map(|power| b.pin(power).unwrap()),
        width: p.width.unwrap_or(1),
        height: p.height.unwrap_or(1),
        order: p.order,
    });
    if let Some(p) = &pixel {
        Strip::new(p.width, p.height, p.order, 8_000_000).map_err(|e| format!("pixel: {e}"))?;
    }
    if pixel.is_some() && mcu == "atmega328p" {
        return Err("pixel requires an RP board".into());
    }
    if b.look.as_ref().is_some_and(|l| {
        l.art.is_some() || l.overhang.is_some() || l.first.is_some() || l.pitch.is_some()
    }) {
        return Err("look: use an outline or an embedded image".into());
    }
    let pads = || b.connectors.iter().flat_map(|h| &h.pins);
    let mut supply = None;
    for pad in pads() {
        let Some(sense) = &pad.sense else { continue };
        let name = pad
            .rail
            .clone()
            .ok_or("pads.sense: use it on a supply pin")?;
        let channel = b
            .pin(&sense.signal)
            .and_then(|pin| pin.checked_sub(26))
            .filter(|channel| mcu.starts_with("rp") && *channel < 4)
            .ok_or("pads.sense: the signal needs an ADC channel of an RP board")?;
        if supply.is_some() {
            return Err("pads.sense: at most one supply".into());
        }
        supply = Some(mimop::definition::SupplyConfig {
            name,
            channel,
            divider: sense.divider,
            millivolts: sense.millivolts,
        });
    }
    let regulator_enable = pads().any(|p| p.rail.as_deref() == Some("3V3_EN"));
    if regulator_enable && !mcu.starts_with("rp") {
        return Err("3V3_EN requires an RP board".into());
    }
    let hash = mimop::state::firmware_fingerprint(source.as_bytes());
    use std::fmt::Write;
    let mut digest = String::with_capacity(64);
    for v in hash {
        write!(digest, "{v:02x}").unwrap();
    }
    Ok(BoardConfig {
        id: intern(id.into()),
        state_id: intern(format!("{id}-{digest}")),
        mcu: intern(mcu.into()),
        package: b.package,
        names,
        leds: std::array::from_fn(|i| leds.get(i).copied()),
        buttons,
        vbus,
        pixel,
        supply,
        regulator_enable,
        flash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimop::{
        board::Board,
        board_io::{BoardInput, BoardSignals},
        state::SaveState,
    };

    #[test]
    fn documented_rp_board() {
        let src = include_str!("../../../docs/boards/custom.md")
            .split_once("```toml\nversion = 1")
            .unwrap()
            .1;
        let src = format!("version = 1{}", src.split_once("```").unwrap().0);
        assert!(src.lines().count() < 30);
        let (config, _) = load("tiny.toml", &src).unwrap();
        assert_eq!(config.leds[0], Some((25, false)));
        assert_eq!(config.pin("LED"), Some(25));
    }

    #[test]
    fn combined_pad_label_uses_one_gpio() {
        let src = include_str!("../../../examples/custom-board/board.toml");
        let combined = src.replace(r#"pins = ["Status""#, r#"pins = ["Status/lamp""#);
        let (_, factory) = load("combined.toml", &combined).unwrap();
        let view = factory.view.unwrap();
        assert_eq!(view.pins[0].name, "Status/lamp");
        assert_eq!(view.pins[0].gpio, Some(3));
        assert!(
            load(
                "mixed.toml",
                &combined.replace("Status/lamp", "Status/Input")
            )
            .is_err()
        );
    }

    #[test]
    fn state_error_points_to_the_matching_file() {
        let src = include_str!("../../../examples/custom-board/board.toml");
        let config = load("test.toml", src).unwrap().0;
        let msg = unknown_state(config.state_id);
        assert!(
            msg.contains("--board")
                && msg.contains("status-board")
                && !msg.contains(config.state_id)
        );
        assert_eq!(
            unknown_state("other"),
            "state file has unknown board 'other'"
        );
    }

    #[test]
    fn boards_reject_unmodelled_wiring() {
        let src = include_str!("../../../examples/custom-board/board.toml");
        for (bad, key) in [
            (src.replace("32_768", "65536"), "flash"),
            (src.replace("16_000_000", "8000000"), "clocks"),
            (src.replace("PB3", "PB9"), "PB9"),
            (src.replace("lamp", "gpio7"), "conflicting"),
            (src.replace("USART0", "USART1"), "serial_bridge"),
        ] {
            let err = load("test.toml", &bad).err().unwrap();
            assert!(err.contains("test.toml") && err.contains(key), "{err}");
        }
    }

    #[test]
    fn rp_boards_choose_their_flash() {
        let board = |flash: &str| {
            load(
                "flash.toml",
                &format!(
                    "version = 1\n[identity]\nid = \"flash\"\nname = \"Flash\"\nmcu = \"rp2040\"\n\
                     [electrical]\nflash = {{ {flash} }}\n"
                ),
            )
        };
        let (config, _) = board("bytes = 16_777_216").unwrap();
        assert_eq!(config.flash, Some(FlashChip::winbond(16 << 20)));
        for (flash, message) in [
            ("bytes = 3_145_728", "power of two"),
            ("bytes = 33_554_432", "power of two"),
            (
                "bytes = 1_048_576, jedec = [200, 64, 21]",
                "last byte is 20",
            ),
        ] {
            let error = board(flash).err().unwrap();
            assert!(error.contains(message), "{error}");
        }
    }

    #[test]
    fn configuring_the_same_package_keeps_the_board() {
        let src = r#"
            version = 1
            [identity]
            id = "my-nano"
            name = "My Nano"
            mcu = "atmega328p"
            package = "VQFN32"
            [electrical]
            leds = [{ signal = "PB5" }]
        "#;
        let config = load("test.toml", src).unwrap().0;
        assert_eq!(config.package, Some("VQFN32"));
        let mut nano = mimop_arduino_nano::ArduinoNano::new();
        nano.soc_mut().gpio.portb.set_port(4);
        let nano = nano.configured(config.clone());
        assert_eq!(nano.soc().gpio.portb.read_pin(), 4);
        let uno = mimop_arduino_uno::ArduinoUno::new().configured(config);
        assert_eq!(uno.soc().variant().package, "VQFN32");
    }

    // ATmega328P §14.2.1, PORTx pulls a released input high.
    #[test]
    fn pressed_switch_survives_restore() {
        let src = include_str!("../../../examples/custom-board/board.toml");
        let config = load("test.toml", src).unwrap().0;
        let make = || mimop_arduino_uno::ArduinoUno::new().configured(config.clone());
        let mut b = make();
        b.soc_mut().gpio.portb.set_port(4);
        assert_eq!(b.soc().gpio.portb.read_pin(), 4);
        b.set_button("Key", true).unwrap();
        let bytes = b.save_state().unwrap();
        let mut next = make();
        next.restore_state(&bytes).unwrap();
        assert_eq!(next.soc().gpio.portb.read_pin(), 0);
        next.set_button("Key", false).unwrap();
        assert_eq!(next.soc().gpio.portb.read_pin(), 4);
        assert!(
            load(
                "test.toml",
                &src.replace("pull = \"none\"", "pull = \"up\"")
            )
            .is_err()
        );
    }

    #[test]
    fn rp_wiring_survives_reset_and_restore() {
        // Pico datasheet §3.1, USB VBUS sense through a divider.
        let src = r#"version = 1
[identity]
id="test-rp"
name="Test"
mcu="rp2040"
[electrical]
aliases={Cable=["GP20"]}
usb={vbus="Cable"}
"#;
        let (config, factory) = load("rp.toml", src).unwrap();
        let mut b = (factory.web)();
        assert_eq!(b.pin_by_name("Cable"), Some(20));
        assert_eq!(b.state_id(), config.state_id);
        b.reset().unwrap();
        let bytes = b.save_state().unwrap();
        let mut other = (factory.web)();
        other.restore_state(&bytes).unwrap();
        assert_eq!(other.state_id(), config.state_id);
    }

    #[test]
    fn rp_supply_pins() {
        let src = |sense: &str| {
            format!(
                "version = 1\nidentity = {{ id = \"test-rp\", name = \"Test\", mcu = \"rp2350\" }}\n\
                 [electrical]\nusb = {{ vbus = \"GP24\" }}\n\
                 [[connectors]]\nid = \"J1\"\npins = [\"3V3_EN\", {{ pin = \"VBAT\", sense = {{ {sense} }} }}]\n"
            )
        };
        let good = src("signal = \"GP28\", divider = 2, millivolts = 3900");
        let (_, factory) = load("rp.toml", &good).unwrap();
        let mut b = (factory.web)();
        assert_eq!(b.host_adc_millivolts(2), Some(1950));
        let caps = b.input_capabilities();
        assert_eq!(caps.buttons, ["bootsel", "run", "3v3_en"]);
        assert_eq!(caps.supply("vbat").map(|s| s.channel), Some(2));
        b.set_button("3v3_en", true).unwrap();
        assert_eq!(b.held_pins(), ["3v3_en"]);
        for sense in [
            "signal = \"GP2\", divider = 2",
            "signal = \"GP30\", divider = 2",
        ] {
            assert!(load("rp.toml", &src(sense)).is_err(), "{sense}");
        }
        let other = good
            .replace("rp2350", "stm32f411")
            .replace("GP24", "PA9")
            .replace("GP28", "PA0");
        assert!(load("rp.toml", &other).is_err());
    }

    // ATmega328P §14.2.1 DDRx/PORTx and §20.6.2 asynchronous reception.
    #[test]
    fn definition_survives_uart_and_random_run_boundaries() {
        let src = include_str!("../../../examples/custom-board/board.toml");
        let def = load("test.toml", src).unwrap().0;
        let make = || mimop_arduino_uno::ArduinoUno::new().configured(def.clone());
        let mut step = make();
        let mut batch = make();
        assert_eq!(step.pin_by_name("lamp"), Some(3));
        assert_eq!(step.pin_label(3), "Status");
        for b in [&mut step, &mut batch] {
            b.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
            b.soc_mut().gpio.portb.set_ddr(8);
            b.soc_mut().gpio.portb.set_port(8);
            assert!(b.led_on());
            b.soc_mut().usart0.io_write(0xc4, 7);
            b.soc_mut().usart0.io_write(0xc1, 0x10);
            assert!(matches!(
                b.push_uart_rx_paced(0, b'Z'),
                mimop::board::UartRxAccept::Accepted { .. }
            ));
        }
        let mut seed = 12345u32;
        for i in 0..32 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            for _ in 0..1 + seed % 67 {
                step.step_one();
            }
            batch.run_until(step.current_tick());
            if i == 0 {
                let bytes = batch.save_state().unwrap();
                batch = make();
                batch.restore_state(&bytes).unwrap();
                let other = load("test.toml", &src.replace("lamp", "light")).unwrap().0;
                assert!(
                    mimop_arduino_uno::ArduinoUno::new()
                        .configured(other)
                        .restore_state(&bytes)
                        .is_err()
                );
            }
            assert_eq!(step.save_state().unwrap(), batch.save_state().unwrap());
        }
    }
}
