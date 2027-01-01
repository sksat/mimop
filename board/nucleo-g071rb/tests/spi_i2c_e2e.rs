use mimop::board_io::BoardInput;
use mimop::{assert_dsl::MemWidth, board::Board as BoardTrait, state::SaveState, time::Tick};
use mimop_nucleo_g071rb::NucleoG071rb as Board;
use mimop_stm32g071::{
    gpio::PortId,
    i2c::{I2cComponent, I2cId::I2c1},
    spi::{SpiComponent, SpiId::Spi1},
};
use mimop_testkit::firmware::build_m0plus_asm;

#[test]
fn serial_firmware() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo") else {
        return;
    };
    let make = || {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b.attach_spi_component(Spi1, SpiComponent::register_file(), Some((PortId::A, 4)));
        b.attach_i2c_component(I2c1, I2cComponent::eeprom24(80, 256, 8, 1));
        b
    };
    let mut b = make();
    let mut frame = None;
    let mut probe = None;
    let mut saved = None;
    let mut irq_saved = None;
    while b.current_tick() < Tick(60000) {
        let at = b.current_tick().0;
        assert!(b.step_one(), "{:?}", b.halt_reason());
        if frame.is_none() && b.soc().bus().peek(0x40013008, 4).unwrap() & 128 != 0 {
            frame = Some(at);
        }
        if let Some(start) = frame
            && at < start + 8 * 2
        {
            let SpiComponent::RegisterFile { command, .. } =
                &b.spi_port(Spi1).components()[0].model
            else {
                panic!()
            };
            assert_eq!(command.is_some(), at + 1 == start + 8 * 2);
        }
        let isr = b.soc().bus().peek(0x40005418, 4).unwrap();
        if probe.is_none() && b.soc().bus().peek(0x40005404, 4).unwrap() & 0x2000 != 0 {
            probe = Some(at);
        }
        if let Some(start) = probe
            && at < start + 11 * 160
        {
            // START, address with ACK, STOP at 16 MHz / 100 kHz.
            assert_eq!(isr & 32 != 0, at + 1 == start + 11 * 160);
        }
        if irq_saved.is_none()
            && matches!(
                b.i2c_port(I2c1).components()[0],
                I2cComponent::Eeprom24 {
                    pointer: 9,
                    pending: Some(_),
                    ..
                }
            )
        {
            irq_saved = Some(b.save_state().unwrap());
        }
        if at == 5000 {
            saved = Some(b.save_state().unwrap());
        }
    }
    assert!(frame.is_some() && probe.is_some());
    for (offset, want) in [
        (0, 0x01332211),
        (4, 0xddccbbaa),
        (8, 0x33221100),
        (12, 0xddccbbaa),
        (16, 1),
        (24, 17),
        (28, 0x20665510),
    ] {
        assert_eq!(
            b.read_memory(0x20000000 + offset, MemWidth::U32),
            Some(want),
            "offset {offset}"
        );
    }
    let SpiComponent::RegisterFile { regs, .. } = &b.spi_port(Spi1).components()[0].model else {
        panic!()
    };
    assert_eq!(regs[0][..3], [17, 34, 51]);
    let I2cComponent::Eeprom24 { memory, .. } = &b.i2c_port(I2c1).components()[0] else {
        panic!()
    };
    assert_eq!(memory[..4], [170, 187, 204, 221]);
    assert_eq!(&memory[8..10], &[85, 102]);
    assert!(irq_saved.is_some());
    for state in [None, saved, irq_saved] {
        let mut other = make();
        if let Some(bytes) = state {
            other.restore_state(&bytes).unwrap();
        }
        while other.current_tick() < Tick(60000) {
            other.run_until(Tick((other.current_tick().0 + 137).min(60000)));
            assert!(!other.is_halted(), "{:?}", other.halt_reason());
        }
        assert_eq!(other.snapshot(), b.snapshot());
        assert!(other.save_state().unwrap() == b.save_state().unwrap());
    }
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
    // DS12232 has no SCK or SCL shared between instances.
    b.attach_bus_component(
        &"spi-regs,sck=PB3,miso=PB4,mosi=PB5,spi=1,cs=PF2"
            .parse()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(b.bus_components()[0].instance, "SPI1");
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
    b.attach_bus_component(&"spi-loopback,sck=PA5,miso=PA6,cs=PD2".parse().unwrap())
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
    let Some(elf) = mimop_testkit::firmware::build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "routed")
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
                1 => Some("SCL PB8 (I2C1_SCL): AF1, needs AF6"),
                _ => Some("SCL PB8 (I2C1_SCL): MODER=analog, needs AF6"),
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
            b.soc_mut().cpu_write32(0x40021024, 1).unwrap();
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
    let Some(elf) = mimop_testkit::firmware::build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "routed")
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
    b.soc_mut().cpu_write32(0x50000424, 6).unwrap();
    assert!(!b.bus_components()[0].routed);
    b.soc_mut().cpu_write32(0x50000424, 0x66).unwrap();
    assert!(b.bus_components()[0].routed);
    b.run_until(Tick(6000));
    assert_eq!(b.soc_mut().cpu_read32(0x20000000).unwrap(), 0xffff);
}

use mimop::board::BoardDebug as _;

use mimop::board::BoardSignals as _;

// RM0444 §32.4.14 SMBus target receiver and §32.6 interrupt requests.
#[test]
fn smbus_slave_interrupts() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "smbus") else {
        return;
    };
    for pec in [0x11, 0x10] {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b.run_until(Tick(500));
        b.i2c_transfer(mimop::board_io::I2cTransfer {
            bus: 1,
            address: 0x61,
            hz: 100_000,
            write: vec![42, pec],
            read: 0,
            restart: false,
        })
        .unwrap();
        b.run_until(Tick(12_000));
        assert!(!b.is_halted(), "{:?}", b.halt_reason());
        assert_eq!(b.take_i2c_result().unwrap().acks, [true, true, pec == 0x11]);
        assert_eq!(b.read_memory(0x20000000, MemWidth::U32), Some(42));
        assert_eq!(
            b.read_memory(0x20000004, MemWidth::U32),
            Some(u64::from(pec))
        );
        let status = b.read_memory(0x20000008, MemWidth::U32).unwrap();
        assert_eq!(status & 0x828, if pec == 0x11 { 0x28 } else { 0x828 });
    }
}

// RM0444 §35.7. The audio endpoint remains connected across an APB reset.
#[test]
fn audio_endpoint() {
    use mimop::{board::BoardSignals as _, bus::BusAccessor};
    let mut b = Board::new();
    let spec = "audio,ck=PA5,ws=PA4,sdout=PA7,mck=PA6,i2s=1"
        .parse()
        .unwrap();
    b.attach_bus_component(&spec).unwrap();
    let bus = b.soc_mut().bus_mut();
    for (a, v) in [
        (0x40021034, 1),
        (0x50000000, 0xaa00),
        (0x40021040, 4096),
        (0x4001301c, 0xe00),
        (0x40021030, 4096),
        (0x40021030, 0),
    ] {
        bus.write32(&(), a, v).unwrap();
    }
    let mut c = Board::new();
    c.restore_state(&b.save_state().unwrap()).unwrap();
    assert_eq!(c.bus_components()[0].instance, "I2S1");
    let bus = c.soc_mut().bus_mut();
    for (o, v) in [(32, 514), (28, 0xe00), (12, 0x7654)] {
        bus.write32(&(), 0x40013000 + o, v).unwrap();
    }
    bus.set_tick(Tick(512));
    assert_eq!(bus.audio_port(Spi1).unwrap().take().unwrap().value, 0x7654);
    assert!(c.bus_components()[0].ever_routed);
}
