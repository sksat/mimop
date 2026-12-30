//! Host-defined models. No board internals or test-only constructors.
use mimop::{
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
use mimop_nucleo_f411re::NucleoF411re as Nucleo;
use mimop_pico::Pico;

#[derive(Clone, Debug, Default)]
struct Shift {
    pico: bool,
    selected: bool,
    save_idle: bool,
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
        self.size.map(|n| vec![self.previous; n]).or_else(|| {
            (self.selected || self.save_idle).then_some(vec![self.previous, self.selected.into()])
        })
    }
    fn restore(&mut self, bytes: &[u8]) -> Result<(), String> {
        let [previous, selected @ 0..=1] = *bytes else {
            return Err("invalid shift register".into());
        };
        self.previous = previous;
        self.selected = selected == 1;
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
    alternate_address: bool,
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
        0x50 + u8::from(self.alternate_address)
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
        mimop_stm32f4::spi::SpiId::One,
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
#[test]
fn pico_resumes_selected_spi_and_addressed_i2c() {
    let mut board = Pico::new();
    board.set_gpio_input(0x30);
    let s = board.soc_mut();
    let p = &mut s.periph;
    p.attach_spi_target(Box::new(Shift {
        pico: true,
        ..Default::default()
    }))
    .unwrap();
    p.attach_i2c_target(Box::new(Counter {
        pico: true,
        ..Default::default()
    }))
    .unwrap();
    // RP2040 §§2.19.2, 4.3. SPI0 on GP16..19, I2C0 on GP4/5 with pull-ups.
    for n in [16, 18, 19, 4, 5] {
        p.io_bank0
            .write(0x40014004 + 8 * n, if n < 6 { 3 } else { 1 });
    }
    p.clocks
        .write(0x48, 2048, mimop_rp2040::bus::WriteKind::Normal);
    p.spi0.write(0, 7);
    p.spi0.write(4, 2);
    p.spi0.write(16, 2);
    for (offset, v) in [(0, 0x63), (4, 0x50), (0x14, 8), (0x18, 8), (0x6c, 1)] {
        p.i2c0.write(offset, v);
    }
    // STR to SSPDR, two read commands to IC_DATA_CMD, then B .;
    // re-enter at a fourth STR once the first I2C byte has arrived.
    let pc = 0x20000000;
    s.bus.sram_mut().load(
        pc,
        &[
            0xaa, 0x60, 0x20, 0x61, 0x21, 0x61, 0xfe, 0xe7, 0xab, 0x60, 0xfe, 0xe7,
        ],
    );
    s.core0.cpu.pc = pc;
    s.core0.cpu.sp_main = 0x20042000;
    s.core0.cpu.r[..6].copy_from_slice(&[0x100, 0x300, 42, 77, 0x40044000, 0x4003c000]);
    for _ in 0..1000 {
        s.step_one();
        if s.periph.i2c0.rx_level() == 1 {
            break;
        }
    }
    assert_eq!(s.periph.i2c0.rx_level(), 1);
    assert_eq!(s.periph.spi0.read_dr(), 0);
    s.core0.cpu.pc = pc + 8;
    s.step_one();
    assert!(s.periph.spi0.shifting());
    let bytes = board.save_state().unwrap();
    let mut copy = Pico::new();
    registry(true).restore(&mut copy, &bytes).unwrap();
    for b in [&mut board, &mut copy] {
        let s = b.soc_mut();
        for _ in 0..300 {
            s.step_one();
        }
        assert_eq!(s.periph.spi0.read_dr(), 42);
        assert_eq!(s.periph.i2c0.read_data_cmd(), 1);
        assert_eq!(s.periph.i2c0.read_data_cmd(), 2);
    }
    assert!(board.save_state().unwrap() == copy.save_state().unwrap());
}

#[test]
fn pico_checks_route_conflicts_and_factory_address() {
    let mut board = Pico::new();
    let p = &mut board.soc_mut().periph;
    p.attach_i2c_target(Box::new(Counter {
        pico: true,
        ..Default::default()
    }))
    .unwrap();
    assert!(
        p.attach_bus_component(&"spi-echo,sck=GP6,mosi=GP7,cs=GP4".parse().unwrap())
            .is_err()
    );
    assert!(
        p.attach_i2c_target(Box::new(Counter {
            pico: true,
            ..Default::default()
        }))
        .is_err()
    );
    let bytes = board.save_state().unwrap();
    let mut wrong = Registry::default();
    wrong
        .register_i2c("test.counter", || {
            Box::new(Counter {
                pico: true,
                alternate_address: true,
                ..Default::default()
            })
        })
        .unwrap();
    assert!(wrong.restore(&mut board, &bytes).is_err());
    assert!(bytes == board.save_state().unwrap());
}

#[test]
fn emulator_routes_targets_by_pin_on_both_families() {
    check(Pico::new, true);
    check(Nucleo::new, false);
    fn check<
        B: mimop::Board
            + mimop::board_io::BoardInput
            + mimop_components::spi_target::SpiHost
            + mimop_components::i2c_target::I2cHost
            + 'static,
    >(
        make: fn() -> B,
        pico: bool,
    ) {
        let mut emu = mimop::Emulator::new(make).unwrap();
        emu.attach_spi_target(Box::new(Shift {
            pico,
            ..Default::default()
        }))
        .unwrap();
        emu.attach_i2c_target(Box::new(Counter {
            pico,
            ..Default::default()
        }))
        .unwrap();
        assert_eq!(emu.bus_components().len(), 2);
    }
}

#[cfg(feature = "cli")]
#[test]
fn registered_rp_board_restores_both_target_types() {
    struct Carrier;
    impl mimop_rp2040::Wiring for Carrier {
        const ID: &'static str = "carrier";
        const LED: u8 = 22;
    }
    let cli = mimop_cli::Cli::new().board("carrier", mimop_rp2040::Board::<Carrier>::new);
    assert_eq!(cli.emulator("carrier").unwrap().board_name(), "carrier");
    let mut emu = mimop::Emulator::new(mimop_rp2040::Board::<Carrier>::new).unwrap();
    assert_eq!(emu.board_name(), "carrier");
    emu.attach_spi_target(Box::new(Shift {
        save_idle: true,
        pico: true,
        ..Default::default()
    }))
    .unwrap();
    emu.attach_i2c_target(Box::new(Counter {
        pico: true,
        ..Default::default()
    }))
    .unwrap();
    let state = emu.save_state().unwrap();
    emu.restore_state(&state).unwrap();
    assert_eq!(emu.bus_components().len(), 2);
    assert!(emu.save_state().unwrap() == state);
    assert!(mimop_cli::Cli::new().emulator("carrier").is_err());
}
