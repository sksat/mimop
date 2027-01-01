use mimop::board_io::BoardInput;
use mimop::{board::Board as BoardTrait, state::SaveState, time::Tick};
use mimop_nucleo_l476rg::NucleoL476rg as Board;
use mimop_stm32l476::{
    gpio::PortId,
    i2c::{I2cComponent, I2cId::I2c1},
    memory_map::*,
    spi::{SpiComponent, SpiId::Spi1},
};

#[test]
fn register_file_and_eeprom() {
    let Some(elf) =
        mimop_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo")
    else {
        return;
    };
    let boot = || {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b.attach_spi_component(Spi1, SpiComponent::register_file(), Some((PortId::A, 4)));
        b.attach_i2c_component(I2c1, I2cComponent::eeprom24(80, 256, 8, 1));
        b
    };
    let mut reference = boot();
    let mut spi = None;
    let mut start = None;
    let mut saved = None;
    let mut stopped = false;
    while reference.current_tick() < Tick(14000) {
        let now = reference.current_tick().0;
        let bus = reference.soc().bus();
        if spi.is_none()
            && let Some(due) = bus.next_event()
        {
            // MMIO occurs at the beginning of the just-retired instruction.
            assert_eq!(due, Tick(now - 1 + 8 * 2));
            spi = Some(due);
        }
        if Some(Tick(now)) == spi {
            assert_eq!(
                reference.soc_mut().cpu_read32(SPI1_BASE + 8).unwrap() & 1,
                1
            );
        }
        if !stopped {
            let isr = reference.soc_mut().cpu_read32(I2C1_BASE + 24).unwrap();
            if start.is_none()
                && reference.soc_mut().cpu_read32(I2C1_BASE + 4).unwrap() & 0x2000 != 0
            {
                start = Some(now - 1);
            }
            if let Some(t) = start {
                if now == t + 500 {
                    saved = Some(reference.save_state().unwrap());
                }
                if isr & 32 != 0 {
                    // START, address, pointer and four bytes, STOP. TXDR is preloaded.
                    let scl_ticks = 4_000_000 / 100_000;
                    assert_eq!(now, t + (1 + 6 * 9 + 1) * scl_ticks);
                    stopped = true;
                }
            }
        }
        assert!(reference.step_one(), "{}", reference.debug_summary());
    }
    assert!(stopped && spi.is_some());
    let mut restored = boot();
    restored.restore_state(&saved.unwrap()).unwrap();
    for mut b in [boot(), restored] {
        while b.current_tick() < Tick(14000) {
            b.run_until(Tick((b.current_tick().0 + 137).min(14000)));
            assert!(!b.is_halted(), "{}", b.debug_summary());
        }
        assert!(b.save_state().unwrap() == reference.save_state().unwrap());
    }
    for (i, v) in [0x00332211, 0x88776655, 0x11, 0x33221100, 0x88776655, 1]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            reference.soc_mut().cpu_read32(0x20000000 + 4 * i as u32),
            Ok(v)
        );
    }
    let SpiComponent::RegisterFile { regs, .. } = &reference.spi_port(Spi1).components()[0].model
    else {
        panic!()
    };
    assert_eq!(&regs[0][4..7], &[17, 34, 51]);
    let I2cComponent::Eeprom24 { memory, .. } = &reference.i2c_port(I2c1).components()[0] else {
        panic!()
    };
    assert_eq!(&memory[16..20], &[0x55, 0x66, 0x77, 0x88]);
}

#[test]
fn device_resolution() {
    let mut b = Board::new();
    assert!(b.bus_component_support());
    for spec in [
        "spi-regs,sck=PA5,mosi=PB15",
        "spi-regs,sck=PA5,mosi=PA7,spi=2",
        "spi-regs,sck=LED,mosi=PA7,cs=PA5",
        "spi-regs,sck=PA5,mosi=PA7,cs=PD15",
        "24c02,scl=PB8,sda=UNKNOWN",
    ] {
        assert!(
            b.attach_bus_component(&spec.parse().unwrap()).is_err(),
            "{spec}"
        );
    }
    let ambiguous = "spi-regs,sck=PB3,miso=PB4,mosi=PB5";
    let err = b
        .attach_bus_component(&ambiguous.parse().unwrap())
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("SPI1 (AF5)") && err.contains("SPI3 (AF6)") && err.contains("spi=N"),
        "{err}"
    );
    b.attach_bus_component(&format!("{ambiguous},spi=3").parse().unwrap())
        .unwrap();
    assert_eq!(b.bus_components()[0].instance, "SPI3");
    b.attach_bus_component(&"spi-echo,sck=LED,mosi=PA7,cs=GPIO0".parse().unwrap())
        .unwrap();
    assert_eq!(
        b.bus_components()[1].spec.to_string(),
        "spi-echo,sck=PA5,mosi=PA7,cs=PA0"
    );
    assert!(
        b.attach_bus_component(&"spi-loopback,sck=PA5,miso=PA6,cs=PA0".parse().unwrap())
            .is_err()
    );
    b.attach_spi_component(Spi1, SpiComponent::Loopback, None);
    b.attach_bus_component(&"spi-loopback,sck=PA5,miso=PA6,cs=PH1".parse().unwrap())
        .unwrap();
    b.attach_bus_component(&"i2c-regs@0x3c,scl=PB8,sda=PB9".parse().unwrap())
        .unwrap();
    assert!(
        b.attach_bus_component(&"24c02@0x3c,scl=PB8,sda=PB9".parse().unwrap())
            .is_err()
    );
    assert_eq!(b.fork().unwrap().bus_components(), b.bus_components());
    // A routed port without a corresponding board spec must not survive restore.
    b.soc_mut().attach_i2c_component_routed(
        I2c1,
        I2cComponent::register_file(0x40),
        ((PortId::B, 8), (PortId::B, 9)),
    );
    assert!(b.fork().is_err());
}

#[test]
fn pin_routed_firmware() {
    let Some(elf) = mimop_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };
    let run = |wrong: u32, restore: bool| {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        for spec in [
            "spi-regs,sck=PA5,miso=PA6,mosi=PA7,cs=PA4",
            "24c02,scl=PB8,sda=PB9",
        ] {
            b.attach_bus_component(&spec.parse().unwrap()).unwrap();
        }
        b.soc_mut().cpu_write32(0x20000004, wrong).unwrap();
        b.run_until(Tick(500));
        if restore {
            b = b.fork().unwrap();
        }
        b.run_until(Tick(30000));
        assert!(!b.is_halted(), "{:?}", b.halt_reason());
        let devices = b.bus_components();
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].selected, Some(false));
        assert!(devices.iter().all(|d| d.routed == (wrong == 0)));
        let scl = &devices[1].signals[0];
        assert_eq!(scl.linked, wrong == 0);
        assert_eq!(
            scl.reason.as_deref(),
            match wrong {
                0 => None,
                1 => Some("SCL PB8 (I2C1_SCL): AF1, needs AF4"),
                _ => Some("SCL PB8 (I2C1_SCL): MODER=analog, needs AF4"),
            }
        );
        let result = b.soc_mut().cpu_read32(0x20000000).unwrap();
        assert_eq!(result, if wrong != 0 { 0x01ff } else { 0x2a0b });
        let SpiComponent::RegisterFile { regs, .. } = &b.spi_port(Spi1).components()[0].model
        else {
            panic!()
        };
        assert_eq!(regs[0][0], if wrong != 0 { 0 } else { 11 });
        let state = b.save_state().unwrap();
        if restore {
            b.soc_mut().cpu_write32(0x4002102c, 1).unwrap();
            assert!(!b.bus_components()[0].routed);
            assert!(b.bus_components()[1].routed);
            b.reset().unwrap();
            assert!(b.bus_components().iter().all(|d| !d.routed));
        }
        state
    };
    run(1, false);
    run(2, false);
    assert!(run(0, false) == run(0, true));
}

#[test]
fn losing_sda_before_stop_discards_the_page() {
    let Some(elf) = mimop_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };

    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    b.attach_bus_component(&"24c02,scl=PB8,sda=PB9".parse().unwrap())
        .unwrap();
    while !matches!(
        b.i2c_port(I2c1).components()[0],
        I2cComponent::Eeprom24 {
            pending: Some(_),
            ..
        }
    ) {
        assert!(b.current_tick() < Tick(3000) && b.step_one());
    }
    let mut b = b.fork().unwrap();
    b.soc_mut().cpu_write32(0x48000424, 4).unwrap();
    assert!(!b.bus_components()[0].routed);
    b.soc_mut().cpu_write32(0x48000424, 0x44).unwrap();
    assert!(b.bus_components()[0].routed);
    b.run_until(Tick(6000));
    assert_eq!(b.soc_mut().cpu_read32(0x20000000).unwrap(), 0xffff);
}

use mimop::board::BoardSignals as _;

// RM0351 §43. SCK, FS and SD must name the same SAI block.
#[test]
fn sai_endpoint() {
    use mimop::board::BoardSignals as _;
    let mut board = Board::new();
    let name = "audio,ck=PB3,ws=PA4,sdin=PB5,sai=1B";
    let spec = name.parse().unwrap();
    let wrong = name.replace("1B", "2B");
    assert!(board.attach_bus_component(&wrong.parse().unwrap()).is_err());
    board.attach_bus_component(&spec).unwrap();
    assert!(board.attach_bus_component(&spec).is_err());
    let mut restored = Board::new();
    restored
        .restore_state(&board.save_state().unwrap())
        .unwrap();
    assert_eq!(restored.bus_components()[0].instance, "SAI1B");
    assert_eq!(restored.bus_components()[0].spec.to_string(), name);
}
