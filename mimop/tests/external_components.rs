//! Host-defined models. No board internals or test-only constructors.
use mimop::{
    boards::nucleo_f411re::NucleoF411reSystem as Nucleo,
    components::{
        bus_wiring::PinWiring,
        external::{Component, MAX_COMPONENT_BYTES, Registry},
        i2c_target::I2cTarget,
        spi_target::SpiTarget,
    },
    core::{
        bus::BusAccessor,
        bus_component::BusSignal::{self, *},
        state::{SaveState, StateError},
        time::Tick,
    },
};

#[derive(Clone, Debug, Default)]
struct Shift {
    pico: bool,
    selected: bool,
    previous: u8,
    version: u32,
    size: Option<usize>,
}
impl Component for Shift {
    fn id(&self) -> &str {
        "test.shift"
    }
    fn version(&self) -> u32 {
        self.version
    }
    fn pins(&self) -> Vec<(BusSignal, String)> {
        let names = if self.pico {
            ["GP18", "GP19", "GP16", "GP17"]
        } else {
            ["PA5", "PA7", "PA6", "PA4"]
        };
        [Sck, Mosi, Miso, Cs]
            .into_iter()
            .zip(names.map(String::from))
            .collect()
    }
    fn save(&self) -> Option<Vec<u8>> {
        self.size
            .map(|n| vec![self.previous; n])
            .or_else(|| self.selected.then_some(vec![self.previous, 1]))
    }
    fn restore(&mut self, bytes: &[u8]) -> Result<(), String> {
        let [previous, 1] = *bytes else {
            return Err("invalid shift register".into());
        };
        self.previous = previous;
        self.selected = true;
        Ok(())
    }
}
impl SpiTarget for Shift {
    fn select(&mut self, selected: bool) {
        self.selected = selected;
    }
    fn exchange(&mut self, mosi: u16, bits: u8) -> u16 {
        assert!(self.selected);
        assert_eq!(bits, 8);
        std::mem::replace(&mut self.previous, mosi as u8) as u16
    }
}
#[derive(Clone, Debug, Default)]
struct Counter {
    pico: bool,
    value: u8,
}
impl Component for Counter {
    fn id(&self) -> &str {
        "test.counter"
    }
    fn version(&self) -> u32 {
        1
    }
    fn pins(&self) -> Vec<(BusSignal, String)> {
        let names = if self.pico {
            ["GP5", "GP4"]
        } else {
            ["PB8", "PB9"]
        };
        [Scl, Sda]
            .into_iter()
            .zip(names.map(String::from))
            .collect()
    }
    fn save(&self) -> Option<Vec<u8>> {
        Some(vec![self.value])
    }
    fn restore(&mut self, bytes: &[u8]) -> Result<(), String> {
        let [value] = *bytes else {
            return Err("invalid count".into());
        };
        self.value = value;
        Ok(())
    }
}
impl I2cTarget for Counter {
    fn address(&self) -> u8 {
        0x50
    }
    fn start(&mut self) {}
    fn write(&mut self, b: u8) -> bool {
        self.value = b;
        true
    }
    fn read(&mut self) -> u8 {
        self.value += 1;
        self.value
    }
    fn stop(&mut self) {}
}
fn registry(pico: bool) -> Registry {
    let mut r = Registry::default();
    r.register_spi("test.shift", move || {
        Box::new(Shift {
            pico,
            ..Default::default()
        })
    })
    .unwrap();
    r.register_i2c("test.counter", move || {
        Box::new(Counter {
            pico,
            ..Default::default()
        })
    })
    .unwrap();
    r
}
fn source(size: Option<usize>, version: u32) -> Nucleo {
    let mut b = Nucleo::new();
    b.attach_spi_target(Box::new(Shift {
        size,
        version,
        ..Default::default()
    }))
    .unwrap();
    b
}
#[test]
fn unsavable_component_is_named() {
    assert!(
        matches!(source(None,0).save_state(),Err(StateError::Unsupported(id)) if id.contains("test.shift"))
    );
}
#[test]
fn duplicate_factory_does_not_replace_the_original() {
    assert!(matches!(
        registry(false).register_i2c("test.shift", || Box::<Counter>::default()),
        Err(StateError::DuplicateComponent(_))
    ));
}
#[test]
fn oversized_component() {
    assert!(matches!(
        source(Some(MAX_COMPONENT_BYTES + 1), 0).save_state(),
        Err(StateError::ComponentTooLarge(_))
    ));
}
fn rejected(registry: Registry, version: u32) -> StateError {
    let mut live = Nucleo::new();
    live.attach_i2c_target(Box::<Counter>::default()).unwrap();
    let before = live.save_state().unwrap();
    let bytes = source(Some(3), version).save_state().unwrap();
    let err = registry.restore(&mut live, &bytes).unwrap_err();
    assert!(before == live.save_state().unwrap());
    err
}
#[test]
fn unknown_id() {
    assert!(matches!(
        rejected(Registry::default(), 0),
        StateError::UnknownComponent(_)
    ))
}
#[test]
fn unsupported_version() {
    assert!(matches!(
        rejected(registry(false), 7),
        StateError::ComponentVersion(_, 7)
    ))
}
#[test]
fn damaged_bytes() {
    assert!(matches!(
        rejected(registry(false), 0),
        StateError::ComponentData(_, _)
    ))
}
#[test]
fn conflicts_are_checked_before_attachment() {
    let mut board = source(None, 0);
    assert!(board.attach_spi_target(Box::<Shift>::default()).is_err());
    board.attach_i2c_target(Box::<Counter>::default()).unwrap();
    assert!(board.attach_i2c_target(Box::<Counter>::default()).is_err());
    assert_eq!(board.wired().len(), 2);
}

#[test]
fn nucleo_resumes_selected_spi_and_i2c_read() {
    let mut board = Nucleo::new();
    let soc = board.soc_mut();
    soc.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 254, 231]);
    soc.reset().unwrap();
    board.attach_spi_target(Box::<Shift>::default()).unwrap();
    board.attach_i2c_target(Box::<Counter>::default()).unwrap();
    const RCC: u32 = 0x40023800;
    const PA: u32 = 0x40020000;
    const PB: u32 = PA + 0x400;
    const SPI: u32 = 0x40013000;
    const I2C: u32 = 0x40005400;
    // RM0383 §§8, 18, 20. PA4 drives CS low, AF5 routes SPI1, AF4 routes I2C1.
    let s = board.soc_mut();
    for (addr, v) in [
        (RCC + 48, 3),
        (RCC + 64, 1 << 21),
        (RCC + 68, 1 << 12),
        (PA, 0xa900),
        (PA + 32, 0x55500000),
        (PB, 0xa0000),
        (PB + 36, 0x44),
        (SPI, 0x354),
        (SPI + 12, 42),
        (I2C + 28, 8),
        (I2C, 257),
    ] {
        s.bus_mut().write32(&(), addr, v).unwrap();
    }
    s.run_until(Tick(80));
    assert_eq!(s.bus_mut().read32(&(), SPI + 12).unwrap(), 0);
    assert_eq!(s.bus_mut().read32(&(), I2C + 20).unwrap(), 1);
    s.bus_mut().write32(&(), I2C + 16, 0xa1).unwrap();
    s.run_until(Tick(240));
    assert_eq!(s.bus_mut().read32(&(), I2C + 20).unwrap(), 2);
    s.bus_mut().read32(&(), I2C + 24).unwrap();
    s.bus_mut().write32(&(), SPI + 12, 77).unwrap();
    s.run_until(Tick(264));
    let bytes = board.save_state().unwrap();
    let mut copy = Nucleo::new();
    let blank = copy.save_state().unwrap();
    let mut missing = Registry::default();
    missing
        .register_spi("test.shift", || Box::<Shift>::default())
        .unwrap();
    assert!(
        matches!(missing.restore(&mut copy,&bytes),Err(StateError::UnknownComponent(id)) if id=="test.counter")
    );
    assert!(blank == copy.save_state().unwrap());
    assert!(registry(true).restore(&mut copy, &bytes).is_err());
    assert!(blank == copy.save_state().unwrap());
    registry(false).restore(&mut copy, &bytes).unwrap();
    for b in [&mut board, &mut copy] {
        let s = b.soc_mut();
        s.run_until(Tick(420));
        assert_eq!(s.bus_mut().read32(&(), SPI + 12).unwrap(), 42);
        assert_eq!(s.bus_mut().read32(&(), I2C + 16).unwrap(), 1);
    }
    assert!(board.save_state().unwrap() == copy.save_state().unwrap());
}

#[test]
fn duplicate_instance_ids_are_rejected_on_save() {
    let mut b = source(Some(2), 0);
    b.attach_spi_component(
        mimop::stm32f4::spi::SpiId::One,
        mimop::components::spi_target::SpiComponent::Custom(Box::new(Shift {
            size: Some(2),
            ..Default::default()
        })),
        None,
    );
    assert!(matches!(
        b.save_state(),
        Err(StateError::DuplicateComponent(_))
    ));
}
