use mimop_blue_pill::BluePillSystem;
use mimop_core::board_io::BoardInput;
use mimop_core::{board::BoardSystem, state::SaveState, time::Tick};
use mimop_stm32f103::{
    gpio::PortId,
    i2c::{I2cComponent, I2cId},
    memory_map::*,
    spi::{SpiComponent, SpiId},
};

fn board(elf: &[u8]) -> BluePillSystem {
    let mut b = BluePillSystem::new();
    b.load_elf(elf).unwrap();
    b.attach_spi_component(
        SpiId::One,
        SpiComponent::register_file(),
        Some((PortId::A, 4)),
    );
    b.attach_i2c_component(I2cId::One, I2cComponent::eeprom24(80, 256, 8, 1));
    b
}

#[test]
fn polling_interrupt_and_dma_replay() {
    let Some(elf) =
        mimop_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo")
    else {
        return;
    };
    let run = |chunk: u64, restore: bool| {
        let mut b = board(&elf);
        for end in [25, 1500, 40000] {
            while b.current_tick().0 < end {
                if chunk == 0 {
                    assert!(b.step_one(), "{:?}", b.halt_reason());
                } else {
                    b.run_until(Tick(end.min(b.current_tick().0 + chunk)));
                    assert!(!b.is_halted(), "{:?}", b.halt_reason());
                }
            }
            if restore && end < 40000 {
                let bytes = b.save_state().unwrap();
                b = BluePillSystem::new();
                b.restore_state(&bytes).unwrap();
            }
        }
        let word = |offset| b.soc().peek(SRAM_BASE + offset, 4).unwrap();
        assert_eq!(word(28), 1, "{:x?}", b.snapshot());
        assert_eq!(word(0), 0x563412);
        assert_eq!(word(4), 0x12);
        assert_eq!(word(8), 0x56341200);
        assert_eq!(word(12), 0x11);
        assert_eq!(word(16), 0x2211);
        assert_eq!(word(20), 0x44332211);
        assert_eq!(word(24), 0x44332211);
        let SpiComponent::RegisterFile { regs, .. } = &b.spi_port(SpiId::One).components()[0].model
        else {
            panic!()
        };
        assert_eq!(&regs[0][..3], &[0x12, 0x34, 0x56]);
        let I2cComponent::Eeprom24 {
            memory, pointer, ..
        } = &b.i2c_port(I2cId::One).components()[0]
        else {
            panic!()
        };
        assert_eq!(&memory[..4], &[17, 34, 51, 68]);
        assert_eq!(*pointer, 4);
        b.snapshot()
    };
    let reference = run(0, false);
    for chunk in [1, 37, 40000] {
        assert_eq!(run(chunk, false), reference);
    }
    assert_eq!(run(997, true), reference);
}

#[test]
fn frame_and_eeprom_stop_ticks() {
    let Some(elf) =
        mimop_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo")
    else {
        return;
    };
    let mut b = board(&elf);
    // Each SRAM marker immediately precedes the MMIO store starting the phase.
    let scl = 2 * 40;
    for (marker, reg, mask, cycles, expected) in [
        (1, SPI1_BASE + 8, 128, 8 * 2, 0),
        (2, I2C1_BASE + 20, 1, scl, 1),
        (3, I2C1_BASE + 20, 2, 9 * scl, 2),
        // EEPROM offset and four data bytes are pipelined without idle SCL periods.
        (4, I2C1_BASE + 20, 4, 5 * 9 * scl, 4),
        (5, I2C1_BASE + 24, 2, scl, 0),
    ] {
        while b.soc().peek(SRAM_BASE + 32, 4) != Some(marker) {
            assert!(b.current_tick().0 < 10000 && b.step_one());
        }
        let end = b.current_tick().0 + cycles;
        b.run_until(Tick(end - 1));
        assert_ne!(b.soc_mut().cpu_read32(reg).unwrap() & mask, expected);
        b.run_until(Tick(end));
        assert_eq!(b.soc_mut().cpu_read32(reg).unwrap() & mask, expected);
    }
}

#[test]
fn device_resolution() {
    let mut b = BluePillSystem::new();
    assert!(b.bus_component_support());
    for spec in [
        "spi-regs,sck=PA5,mosi=PB15",
        "spi-regs,sck=PA5,mosi=PA7,spi=2",
        "spi-regs,sck=GPIO5,mosi=PA7,cs=PA5",
        "spi-regs,sck=PA5,mosi=PA7,cs=PC12",
        "24c02,scl=PB8,sda=UNKNOWN",
        // SPI1_REMAP and I2C1_REMAP move all pads of the controller together.
        "spi-regs,sck=PA5,mosi=PB5",
        "24c02,scl=PB6,sda=PB9",
    ] {
        assert!(
            b.attach_bus_component(&spec.parse().unwrap()).is_err(),
            "{spec}"
        );
    }
    b.attach_bus_component(
        &"spi-echo,sck=GPIO5,mosi=PA7,cs=GPIO0,spi=1"
            .parse()
            .unwrap(),
    )
    .unwrap();
    let devices = b.bus_components();
    let spi = devices.last().unwrap();
    assert_eq!(spi.instance, "SPI1");
    assert_eq!(
        spi.spec.pin(mimop_core::bus_component::BusSignal::Sck),
        Some("PA5")
    );
    assert!(
        b.attach_bus_component(
            &"spi-loopback,sck=PA5,miso=PA6,cs=PA0,spi=1"
                .parse()
                .unwrap()
        )
        .is_err()
    );
    b.attach_spi_component(SpiId::One, SpiComponent::Loopback, None);
    b.attach_bus_component(&"spi-loopback,sck=PA5,miso=PA6,cs=PA1".parse().unwrap())
        .unwrap();
    b.attach_bus_component(&"i2c-regs@0x3c,scl=PB8,sda=PB9,i2c=1".parse().unwrap())
        .unwrap();
    assert!(
        b.attach_bus_component(&"24c02@0x3c,scl=PB8,sda=PB9,i2c=1".parse().unwrap())
            .is_err()
    );
    assert_eq!(b.fork().unwrap().bus_components(), b.bus_components());
    // A routed port without a corresponding board spec must not survive restore.
    b.soc_mut().attach_i2c_component_routed(
        I2cId::One,
        I2cComponent::register_file(0x40),
        ((PortId::B, 8), (PortId::B, 9)),
    );
    assert!(b.fork().is_err());
}

#[test]
fn pin_routed_firmware() {
    let Some(elf) = mimop_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };
    let run = |wrong: u32, restore: bool| {
        let mut b = BluePillSystem::new();
        b.load_elf(&elf).unwrap();
        for spec in [
            "spi-regs,sck=PA5,miso=PA6,mosi=PA7,cs=PA4,spi=1",
            "24c02,scl=PB8,sda=PB9,i2c=1",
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
        assert!(devices.iter().all(|d| d.ever_routed == (wrong == 0)));
        let result = b.soc_mut().cpu_read32(0x20000000).unwrap();
        assert_eq!(result, if wrong != 0 { 0x01ff } else { 0x2a0b });
        let SpiComponent::RegisterFile { regs, .. } = &b.spi_port(SpiId::One).components()[0].model
        else {
            panic!()
        };
        assert_eq!(regs[0][0], if wrong != 0 { 0 } else { 11 });
        let state = b.save_state().unwrap();
        if restore {
            b.soc_mut().cpu_write32(0x4002100c, 4).unwrap();
            assert!(!b.bus_components()[0].routed);
            assert!(b.bus_components()[0].ever_routed);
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
fn remap_requires_swj_release_and_matching_pad_modes() {
    let mut b = BluePillSystem::new();
    for spec in [
        "spi-echo,sck=PB3,miso=PB4,mosi=PB5",
        "24c02,scl=PB6,sda=PB7",
    ] {
        b.attach_bus_component(&spec.parse().unwrap()).unwrap();
    }
    b.soc_mut().cpu_write32(RCC_BASE + 24, 9).unwrap();
    b.soc_mut().cpu_write32(GPIOB_BASE, 0xeea4a444).unwrap();
    for (map, spi, i2c) in [
        (1, false, true),
        (0x01000001, false, true),
        (0x02000001, true, true),
        (0x02000003, true, false),
        (0x02000002, false, false),
        (0x04000001, true, true),
    ] {
        b.soc_mut().cpu_write32(AFIO_BASE + 4, map).unwrap();
        let devices = b.bus_components();
        assert_eq!((devices[0].routed, devices[1].routed), (spi, i2c));
        if map == 1 {
            assert_eq!(
                devices[0].signals[0].reason.as_deref(),
                Some("SCK PB3 (SPI1_SCK): owned by SWJ (JTDO)")
            );
        }
        if map == 0x02000003 {
            assert_eq!(
                devices[1].signals[0].reason.as_deref(),
                Some("SCL PB6 (I2C1_SCL): AFIO I2C1_REMAP=1 routes I2C1 to PB8/PB9")
            );
        }
    }
    for (mode, spi, i2c) in [
        // Analog PB4 has no digital input path for MISO.
        (0xeea0a444, false, true),
        (0xaaa4a444, true, true),
        (0xe4a4a444, true, false),
        (0xeea2a444, false, true),
        (0xeeaaa444, true, true),
        (0xee24a444, false, true),
    ] {
        b.soc_mut().cpu_write32(GPIOB_BASE, mode).unwrap();
        let devices = b.bus_components();
        assert_eq!((devices[0].routed, devices[1].routed), (spi, i2c));
        if mode == 0xe4a4a444 {
            assert_eq!(
                devices[1].signals[0].reason.as_deref(),
                Some("SCL PB6 (I2C1_SCL): CNF/MODE=input floating, needs AF output")
            );
            assert!(devices[1].signals[1].linked);
        }
        if mode == 0xeea0a444 || mode == 0xeea2a444 {
            let miso = devices[0]
                .signals
                .iter()
                .find(|r| r.signal == "MISO")
                .unwrap();
            assert_eq!(
                miso.reason.as_deref(),
                Some(if mode == 0xeea0a444 {
                    "MISO PB4 (SPI1_MISO): analog mode has no digital input"
                } else {
                    "MISO PB4 (SPI1_MISO): CNF/MODE=GPIO output, needs digital input or AF output"
                })
            );
        }
        if spi {
            assert!(devices[0].signals.iter().all(|s| s.linked));
        }
    }
}

#[test]
fn losing_sda_before_stop_discards_the_page() {
    let Some(elf) = mimop_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };

    let mut b = BluePillSystem::new();
    b.load_elf(&elf).unwrap();
    b.attach_bus_component(&"24c02,scl=PB8,sda=PB9,i2c=1".parse().unwrap())
        .unwrap();
    while !matches!(
        b.i2c_port(I2cId::One).components()[0],
        I2cComponent::Eeprom24 {
            pending: Some(_),
            ..
        }
    ) {
        assert!(b.current_tick() < Tick(6000) && b.step_one());
    }
    let mut b = b.fork().unwrap();
    b.soc_mut().cpu_write32(0x40010c04, 0x4444444e).unwrap();
    assert!(!b.bus_components()[0].routed);
    b.soc_mut().cpu_write32(0x40010c04, 0x444444ee).unwrap();
    assert!(b.bus_components()[0].routed);
    b.run_until(Tick(20000));
    assert_eq!(b.soc_mut().cpu_read32(0x20000000).unwrap(), 0xffff);
}

use mimop_core::board::BoardSignals as _;
