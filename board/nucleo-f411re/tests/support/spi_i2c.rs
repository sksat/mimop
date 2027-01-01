use mimop::{
    board::Board as BoardTrait, board_io::BoardInput, bus::BusAccessor, state::SaveState, time::Tick,
};

// Reset HSI, APB dividers of one. Each I2C byte includes its ACK clock.
const FRAME: u64 = 8 * 8;
const SCL: u64 = 2 * 80;
const BYTE: u64 = 9 * SCL;

#[test]
fn serial_firmware() {
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../nucleo-f411re"),
        "spi_i2c_demo",
    ) else {
        return;
    };
    let run = |chunks: &[u64], restore: bool| {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b.attach_spi_component(
            SpiId::One,
            SpiComponent::register_file(),
            Some((PortId::A, 4)),
        );
        b.attach_spi_component(SpiId::Two, SpiComponent::Loopback, None);
        b.attach_i2c_component(I2cId::One, I2cComponent::eeprom24(80, 256, 8, 1));
        let mut n = 0;
        let mut phases = Vec::new();
        let mut due = None;
        let mut dma_checked = false;
        let mut irq_saved = false;
        while b.current_tick().0 < 80000 {
            let now = b.current_tick().0;
            if chunks.is_empty() {
                assert!(b.step_one(), "{:?}", b.halt_reason());
                if !dma_checked && b.soc_mut().bus_mut().read8(&(), 0x20000014).unwrap() == 99 {
                    assert!(
                        matches!(
                            b.i2c_port(I2cId::One).components()[0],
                            I2cComponent::Eeprom24 { pointer: 4, .. }
                        ),
                        "DMA LAST must NACK byte four"
                    );
                    dma_checked = true;
                }
                let next = b.soc().bus().next_event();
                if let Some(end) = due
                    && next != due
                {
                    assert_eq!(b.current_tick(), end);
                }
                if let Some(&(start, _)) = phases.first()
                    && now < start + FRAME
                {
                    let SpiComponent::RegisterFile { command, .. } =
                        &b.spi_port(SpiId::One).components()[0].model
                    else {
                        panic!()
                    };
                    assert_eq!(command.is_some(), b.current_tick().0 == start + FRAME);
                }
                // EEPROM programming waits for STOP after eight SPI frames and seven I2C phases.
                if matches!(phases.len(), 15 | 16) {
                    let I2cComponent::Eeprom24 { memory, .. } =
                        &b.i2c_port(I2cId::One).components()[0]
                    else {
                        panic!()
                    };
                    let committed = phases
                        .get(15)
                        .is_some_and(|&(_, end)| b.current_tick().0 >= end);
                    assert_eq!(memory[3], if committed { 4 } else { 0xff });
                }
                if next != due {
                    if let Some(t) = next {
                        phases.push((now, t.0));
                    }
                    due = next;
                }
            } else {
                b.run_until(Tick((now + chunks[n % chunks.len()]).min(80000)));
                n += 1;
            }
            assert!(!b.is_halted(), "{:?}", b.halt_reason());
            let mid_write = restore
                && !irq_saved
                && matches!(
                    b.i2c_port(I2cId::One).components()[0],
                    I2cComponent::Eeprom24 {
                        pointer: 9,
                        pending: Some(_),
                        ..
                    }
                );
            if mid_write || restore && matches!(now, 40 | 3000) {
                irq_saved |= mid_write;
                let saved = b.save_state().unwrap();
                b = Board::new();
                b.restore_state(&saved).unwrap();
            }
        }
        let bytes: [u8; 21] = std::array::from_fn(|i| {
            b.soc_mut()
                .bus_mut()
                .read8(&(), 0x20000000 + i as u32)
                .unwrap()
        });
        assert_eq!(
            bytes,
            [
                11, 22, 33, 1, 1, 2, 1, 2, 3, 4, 77, 0, 0, 11, 22, 33, 1, 2, 3, 4, 99
            ]
        );
        let SpiComponent::RegisterFile { regs, .. } = &b.spi_port(SpiId::One).components()[0].model
        else {
            panic!()
        };
        assert_eq!(&regs[0][..3], &[11, 22, 33]);
        assert!(!restore || irq_saved);
        assert!(!chunks.is_empty() || dma_checked);
        assert_eq!(
            b.soc_mut().bus_mut().read32(&(), 0x2000001c).unwrap(),
            0x00665501
        );
        let I2cComponent::Eeprom24 {
            memory, pointer, ..
        } = &b.i2c_port(I2cId::One).components()[0]
        else {
            panic!()
        };
        assert_eq!(*pointer, 10);
        assert_eq!(&memory[8..10], &[85, 102]);
        assert_eq!(&memory[..4], &[1, 2, 3, 4]);
        if chunks.is_empty() {
            for (i, (start, end)) in phases.iter().take(16).enumerate() {
                let ticks = match i {
                    0..=7 => FRAME,
                    8 | 15 => SCL,
                    _ => BYTE,
                };
                assert_eq!(*end, start + ticks, "phase {i}");
            }
            assert!(phases.len() >= 16);
        }
        b.save_state().unwrap()
    };
    let reference = run(&[], false);
    for state in [
        run(&[], true),
        run(&[80000], false),
        run(&[3, 71, 1001], false),
    ] {
        assert!(state == reference);
    }
}

#[test]
fn device_resolution() {
    let mut b = Board::new();
    assert!(b.bus_component_support());
    for spec in [
        "spi-regs,sck=PA5,mosi=PB15",
        "spi-regs,sck=PA5,mosi=PA7,spi=3",
        "spi-regs,sck=LD2,mosi=PA7,cs=PA5",
        "spi-regs,sck=PA5,mosi=PA7,cs=PB11",
        "24c02,scl=PB8,sda=PD0",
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
        err.contains("SPI1 (AF5)") && err.contains("SPI3 (AF6)"),
        "{err}"
    );
    b.attach_bus_component(&format!("{ambiguous},spi=3").parse().unwrap())
        .unwrap();
    assert_eq!(b.bus_components()[0].instance, "SPI3");
    b.attach_bus_component(&"spi-echo,sck=LD2,mosi=PA7,cs=A0".parse().unwrap())
        .unwrap();
    assert_eq!(
        b.bus_components()[1].spec.to_string(),
        "spi-echo,sck=PA5,mosi=PA7,cs=PA0"
    );
    assert!(
        b.attach_bus_component(&"spi-loopback,sck=PA5,miso=PA6,cs=PA0".parse().unwrap())
            .is_err()
    );
    b.attach_spi_component(SpiId::One, SpiComponent::Loopback, None);
    b.attach_bus_component(&"spi-loopback,sck=PA5,miso=PA6,cs=PD2".parse().unwrap())
        .unwrap();
    b.attach_bus_component(&"i2c-regs@0x3c,scl=PB8,sda=PB9".parse().unwrap())
        .unwrap();
    assert_eq!(b.fork().unwrap().bus_components(), b.bus_components());
}

#[test]
fn pin_routed_firmware() {
    let Some(elf) = mimop_testkit::firmware::build_m4_asm(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../nucleo-f411re"),
        "routed",
    ) else {
        return;
    };
    let run = |wrong: u32, restore: bool| {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        for spec in [
            "spi-regs,sck=PA5,miso=PA6,mosi=PA7,cs=PB6",
            "24c02,scl=PB8,sda=PB9",
        ] {
            b.attach_bus_component(&spec.parse().unwrap()).unwrap();
        }
        b.soc_mut().cpu_write32(0x20000004, wrong).unwrap();
        b.run_until(Tick(3500));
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
        let scl = &devices[1].signals[0];
        assert_eq!(scl.linked, wrong == 0);
        assert_eq!(scl.reason.as_deref(),match wrong {
            0=>None,
            1=>Some("SCL PB8 (I2C1_SCL): AF5, needs AF4"),
            _=>Some("SCL PB8 (I2C1_SCL): MODER=input, needs AF4"),
        });
        let result = b.soc_mut().bus_mut().read32(&(), 0x20000000).unwrap();
        assert_eq!(result, if wrong != 0 { 0x01ff } else { 0x2a0b });
        let SpiComponent::RegisterFile { regs, .. } = &b.spi_port(SpiId::One).components()[0].model
        else {
            panic!()
        };
        assert_eq!(regs[0][0], if wrong != 0 { 0 } else { 11 });
        b.soc_mut().cpu_write32(0x40020400, 0).unwrap();
        let released = &b.bus_components()[1];
        assert!(!released.routed);
        assert_eq!(released.ever_routed, wrong == 0);
        assert_eq!(b.fork().unwrap().bus_components(), b.bus_components());
        b.save_state().unwrap()
    };
    run(1, false);
    run(2, false);
    assert!(run(0, false) == run(0, true));
}

use mimop::board::BoardSignals as _;

// RM0383 §20.4 and RM0390 §26.6. I2S1 has one bidirectional SD line.
#[test]
fn audio_endpoint() {
    use mimop::board::BoardSignals as _;
    let mut b = Board::new();
    let name = "audio,ck=PA5,ws=PA4,sdout=PA7,i2s=1";
    for wrong in [
        "audio,ck=PA5,ws=PA4,sdout=PA6",
        "audio,ck=PA5,ws=PA4,sdout=PA7,sdin=PB5",
    ] {
        assert!(b.attach_bus_component(&wrong.parse().unwrap()).is_err());
    }
    b.attach_bus_component(&name.parse().unwrap()).unwrap();
    assert!(b.attach_bus_component(&name.parse().unwrap()).is_err());
    let mut c = Board::new();
    c.restore_state(&b.save_state().unwrap()).unwrap();
    assert_eq!(c.bus_components()[0].instance, "I2S1");
    assert!(!c.bus_components()[0].routed);
    let bus = c.soc_mut().bus_mut();
    for (a, v) in [
        (0x40023830, 1),
        (0x40023844, 4096),
        (0x40020000, 0xaa00),
        (0x40020020, 0x55550000),
        (0x40023884, 8 | (100 << 6) | (2 << 24) | (2 << 28)),
        (0x40023800, 0x04000083),
        (0x40013020, 2),
        (0x4001301c, 0xe00),
        (0x4001300c, 0x3456),
    ] {
        bus.write32(&(), a, v).unwrap();
    }
    bus.set_now(Tick(11));
    assert_eq!(
        bus.audio_port(SpiId::One).unwrap().take().unwrap().value,
        0x3456
    );
    assert!(c.bus_components()[0].routed);
    assert!(c.bus_components()[0].ever_routed);
}
