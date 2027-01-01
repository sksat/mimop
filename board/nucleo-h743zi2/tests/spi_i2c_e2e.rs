use mimop::board_io::BoardInput;
mod common;
use common::*;
use mimop::state::SaveState;
use mimop_stm32h743::{
    gpio::PortId,
    i2c::{I2cComponent, I2cId::*},
    spi::{SpiComponent, SpiId::*},
};

#[test]
fn serial_firmware() {
    let Some(mut b) = boot("spi_i2c_demo") else {
        return;
    };
    b.attach_spi_component(Spi1, SpiComponent::register_file(), Some((PortId::A, 4)));
    for id in [Spi4, Spi6] {
        b.attach_spi_component(id, SpiComponent::Loopback, None);
    }
    for id in [I2c1, I2c4] {
        b.attach_i2c_component(id, I2cComponent::eeprom24(0x50, 256, 8, 1));
    }
    let mut checkpoints = vec![b.save_state().unwrap()];
    let mut ticks = Vec::new();
    while b.soc().current_tick().0 < 24000 {
        assert!(b.step_one(), "{}", b.debug_summary());
        let stage = b.soc().cpu().r[7] as usize;
        if stage == ticks.len() + 1 && stage <= 11 {
            ticks.push(b.soc().current_tick().0);
            // Both PCLKs equal HSI. The start store precedes the stage marker by two ticks.
            // SPI4: 8 bits × 2^(5+1) gives 1139 - 2 + 512 = 1649.
            // I2C1: TIMINGR=0x1f1f gives 5293 - 2 + (32 + 32) = 5355 for START.
            match stage {
                4 => assert_eq!(b.soc().bus().next_event(), Some(Tick(1649))),
                6 => assert_eq!(b.soc().bus().next_event(), Some(Tick(5355))),
                _ => {}
            }
        }
        if stage == checkpoints.len() && stage <= 10 {
            assert!(
                b.soc()
                    .bus()
                    .next_event()
                    .is_some_and(|t| t > b.soc().current_tick())
            );
            checkpoints.push(b.save_state().unwrap());
        }
    }
    assert_eq!(b.soc().cpu().r[7], 11, "{}", b.debug_summary());
    assert_eq!(
        ticks,
        [
            50, 581, 927, 1139, 3233, 5293, 9674, 10390, 14838, 18512, 20375
        ]
    );
    assert_eq!(checkpoints.len(), 11);
    let end = b.soc().current_tick();
    let expected = b.save_state().unwrap();
    for (stage, state) in checkpoints.iter().enumerate() {
        let mut copy = Board::new();
        copy.restore_state(state).unwrap();
        run(&mut copy, end.0);
        assert_eq!(copy.soc().current_tick(), end);
        assert!(copy.save_state().unwrap() == expected, "stage {stage}");
    }
    let mut chunked = Board::new();
    chunked.restore_state(&checkpoints[0]).unwrap();
    let mut boundaries: Vec<_> = (97..end.0).step_by(97).collect();
    boundaries.extend(ticks.iter().flat_map(|&t| [t - 1, t, t + 1]));
    boundaries.sort_unstable();
    boundaries.dedup();
    for t in boundaries {
        run(&mut chunked, t);
    }
    run(&mut chunked, end.0);
    assert!(chunked.save_state().unwrap() == expected, "chunked run");
    let mut read = |a| b.soc_mut().cpu_read32(a).unwrap();
    assert_eq!(read(0x20000000), 0);
    assert_eq!(read(0x20000004), 0x492a);
    assert_eq!(read(0x20000008) & 24, 16);
    assert_eq!(read(0x2000000c) & 24, 24);
    assert_eq!(read(0x20000010) & 24, 0);
    assert_eq!(read(0x24000004), 0x87654321);
    assert_eq!(read(0x38000004), 0x12345678);
    assert_eq!(read(0x20000014), 0x5527);
    assert_eq!(read(0x3800000c), 0xbbaa);
    let SpiComponent::RegisterFile { regs, command } = &b.spi_port(Spi1).components()[0].model
    else {
        panic!()
    };
    assert_eq!(&regs[0][..2], &[42, 73]);
    assert_eq!(*command, None);
    for (id, index, data) in [
        (I2c1, 0, &[39][..]),
        (I2c1, 8, &[85]),
        (I2c4, 0, &[170, 187]),
    ] {
        let I2cComponent::Eeprom24 { memory, .. } = &b.i2c_port(id).components()[0] else {
            panic!()
        };
        assert_eq!(&memory[index..index + data.len()], data);
    }
}

#[test]
fn device_resolution() {
    let mut b = Board::new();
    assert!(b.bus_component_support());
    for spec in [
        "spi-regs,sck=PA5,mosi=PB15",
        "spi-regs,sck=PA5,mosi=PA7,spi=2",
        "spi-regs,sck=GPIO5,mosi=PA7,cs=PA5",
        "spi-regs,sck=PA5,mosi=PA7,cs=PH2,spi=1",
        "24c02,scl=PB8,sda=UNKNOWN",
    ] {
        assert!(
            b.attach_bus_component(&spec.parse().unwrap()).is_err(),
            "{spec}"
        );
    }

    for (spec, first, second, hint) in [
        (
            "spi-regs,sck=PA5,miso=PA6,mosi=PA7",
            "SPI1 (AF5)",
            "SPI6 (AF8)",
            "spi=N",
        ),
        ("24c02,scl=PB8,sda=PB9", "I2C1 (AF4)", "I2C4 (AF6)", "i2c=N"),
    ] {
        let err = b
            .attach_bus_component(&spec.parse().unwrap())
            .unwrap_err()
            .to_string();
        assert!(
            err.contains(first) && err.contains(second) && err.contains(hint),
            "{err}"
        );
    }
    b.attach_bus_component(&"spi-regs,sck=PE2,miso=PE5,mosi=PE6,cs=PH1".parse().unwrap())
        .unwrap();
    assert_eq!(b.bus_components()[0].instance, "SPI4");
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
        spi.spec.pin(mimop::bus_component::BusSignal::Sck),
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
    b.attach_spi_component(Spi1, SpiComponent::Loopback, None);
    b.attach_bus_component(
        &"spi-loopback,sck=PA5,miso=PA6,cs=PF1,spi=1"
            .parse()
            .unwrap(),
    )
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
        I2c1,
        I2cComponent::register_file(0x40),
        ((PortId::B, 8), (PortId::B, 9)),
    );
    assert!(b.fork().is_err());
}

#[test]
fn pin_routed_firmware() {
    let Some(elf) = mimop_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };
    let run = |wrong: u32, restore: bool| {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        for spec in [
            "spi-regs,sck=PA5,miso=PA6,mosi=PA7,cs=PA4,spi=1",
            "24c02,scl=PB8,sda=PB9,i2c=1",
        ] {
            b.attach_bus_component(&spec.parse().unwrap()).unwrap();
        }
        b.soc_mut().cpu_write32(0x20000004, wrong).unwrap();
        b.run_until(Tick(100));
        // PA4 is driven solely by SPI1 NSS (SSOE), active through both bytes.
        assert_eq!(b.bus_components()[0].selected, Some(true));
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
                1 => Some("SCL PB8 (I2C1_SCL): AF6, needs AF4"),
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
            b.soc_mut().cpu_write32(0x58024488, 1).unwrap();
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
    let Some(elf) = mimop_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };

    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    b.attach_bus_component(&"24c02,scl=PB8,sda=PB9,i2c=1".parse().unwrap())
        .unwrap();
    while !matches!(
        b.i2c_port(I2c1).components()[0],
        I2cComponent::Eeprom24 {
            pending: Some(_),
            ..
        }
    ) {
        assert!(b.current_tick() < Tick(6000) && b.step_one());
    }
    let mut b = b.fork().unwrap();
    b.soc_mut().cpu_write32(0x58020424, 4).unwrap();
    assert!(!b.bus_components()[0].routed);
    b.soc_mut().cpu_write32(0x58020424, 0x44).unwrap();
    assert!(b.bus_components()[0].routed);
    b.run_until(Tick(20000));
    assert_eq!(b.soc_mut().cpu_read32(0x20000000).unwrap(), 0xffff);
}

#[test]
fn reload_drops_wired_components() {
    let Some(elf) = mimop_testkit::firmware::build_h743_asm(env!("CARGO_MANIFEST_DIR"), "routed")
    else {
        return;
    };
    let mut b = Board::new();
    b.load_elf(&elf).unwrap();
    b.attach_bus_component(&"24c02,scl=PB8,sda=PB9,i2c=1".parse().unwrap())
        .unwrap();
    b.attach_spi_component(Spi4, SpiComponent::Loopback, None);
    b.load_elf(&elf).unwrap();
    assert!(b.bus_components().is_empty());
    assert!(b.i2c_port(I2c1).components().is_empty());
    assert!(b.spi_port(Spi4).components().is_empty());
    // The spec that was dropped can be wired again on the new image.
    b.attach_bus_component(&"24c02,scl=PB8,sda=PB9,i2c=1".parse().unwrap())
        .unwrap();
    assert_eq!(b.bus_components().len(), 1);
}

use mimop::board::BoardSignals as _;

// RM0433 §50.9, DS12110 alternate functions for SPI1/I2S1.
#[test]
fn audio_endpoint_validates_direction_and_survives_restore() {
    let mut b = Board::new();
    for invalid in [
        "audio,ck=PA5,ws=PA4,sdout=PA6",
        "audio,ck=PA5,ws=PA4,sdin=PA7",
        "audio,ck=PA5,ws=PA4,sdout=PA7,mck=PC7",
        "audio,ck=PA5,ws=PA3,sdout=PA7",
    ] {
        assert!(b.attach_bus_component(&invalid.parse().unwrap()).is_err());
    }
    let name = "audio,ck=PA5,ws=PA4,sdout=PA7,sdin=PA6,mck=PC4,i2s=1";
    let spec = name.parse().unwrap();
    assert_eq!(b.attach_bus_component(&spec).unwrap(), 0);
    assert!(b.attach_bus_component(&spec).is_err());
    let mut restored = Board::new();
    restored.restore_state(&b.save_state().unwrap()).unwrap();
    let info = restored.bus_components();
    assert_eq!(info[0].instance, "I2S1");
    assert_eq!(info[0].spec.to_string(), name);
    assert!(!info[0].routed);
}

fn idle() -> Board {
    let mut board = Board::new();
    let b = board.soc_mut().bus_mut();
    b.load_flash(0, &0x20005000u32.to_le_bytes());
    b.load_flash(4, &0x08000101u32.to_le_bytes());
    b.load_flash(0x100, &0xe7feu16.to_le_bytes());
    board.soc_mut().reset().unwrap();
    board
}

// RM0433 §50.9. Philips sends WS one bit before the MSB. Settle WS and SD
// before CK on the receiving board, including on the first edge after restore.
#[test]
fn digital_audio_between_boards() {
    use mimop::bus::BusAccessor;
    use mimop_stm32h743::spi::bit::*;
    let (mut tx, mut rx, mut wrong) = (idle(), idle(), idle());
    for (board, mode) in [(&mut tx, 5), (&mut rx, 3), (&mut wrong, 1)] {
        let b = board.soc_mut().bus_mut();
        for (addr, value) in [
            (0x58024450, 4 << 12),
            (0x580244f0, 1 << 12),
            (0x580244e0, 1),
            (0x58020020, 0x55550000),
            (0x58020000, 0xaa00),
            (0x40013050, mode | (2 << 16)),
            (0x40013000, CR1_SPE),
        ] {
            b.write32(&(), addr, value).unwrap();
        }
        if mode == 5 {
            b.write32(&(), 0x40013020, 0x7fff8000).unwrap();
        }
        b.write32(&(), 0x40013000, CR1_SPE | CR1_CSTART).unwrap();
    }
    assert!(
        tx.run_linked_spi_until(Spi1, &mut wrong, Spi1, Tick(2))
            .is_err()
    );
    assert_eq!(tx.current_tick(), Tick(0));
    for (board, moder) in [(&mut tx, 0x8a00), (&mut rx, 0x2a00)] {
        board
            .soc_mut()
            .bus_mut()
            .write32(&(), 0x58020000, moder)
            .unwrap();
    }
    tx.run_linked_spi_until(Spi1, &mut rx, Spi1, Tick(38))
        .unwrap();
    assert_eq!(tx.gpio_output_state().output_enable & 0xb0, 0xb0);
    let (mut a, mut b) = (idle(), idle());
    a.restore_state(&tx.save_state().unwrap()).unwrap();
    b.restore_state(&rx.save_state().unwrap()).unwrap();
    for (src, dst) in [(&mut tx, &mut rx), (&mut a, &mut b)] {
        src.run_linked_spi_until(Spi1, dst, Spi1, Tick(148))
            .unwrap();
        let bus = dst.soc_mut().bus_mut();
        assert_eq!(bus.read32(&(), 0x40013030).unwrap(), 0x7fff8000);
    }
}

// RM0433 §50.5. Motorola full duplex. Deliver the final clock before releasing NSS.
#[test]
fn digital_spi_between_boards() {
    use mimop::bus::BusAccessor;
    use mimop_stm32h743::spi::bit::*;
    for mode in [0, CFG2_CPOL, CFG2_CPHA, CFG2_CPOL | CFG2_CPHA] {
        let (mut m, mut s) = (idle(), idle());
        s.drive_gpio(4, Some(true)).unwrap();
        for (board, master) in [(&mut s, false), (&mut m, true)] {
            let b = board.soc_mut().bus_mut();
            for (addr, value) in [
                (0x58024450, 4 << 12),
                (0x580244f0, 1 << 12),
                (0x580244e0, 1),
                (0x58020020, 0x55550000),
                (0x58020000, 0xaa00),
                (0x40013008, 7),
                (
                    0x4001300c,
                    mode | if master { CFG2_MASTER | CFG2_SSOE } else { 0 },
                ),
                (0x40013004, 1),
            ] {
                b.write32(&(), addr, value).unwrap();
            }
            b.write32(&(), 0x40013000, CR1_SPE).unwrap();
            b.write8(&(), 0x40013020, if master { 0xa5 } else { 0x93 })
                .unwrap();
            if master {
                b.write32(&(), 0x40013000, CR1_SPE | CR1_CSTART).unwrap();
            }
        }
        assert!(m.run_linked_spi_until(Spi1, &mut s, Spi2, Tick(7)).is_err());
        assert_eq!(m.current_tick(), Tick(0));
        m.run_linked_spi_until(Spi1, &mut s, Spi1, Tick(7)).unwrap();
        assert_eq!(m.gpio_output_state().output_enable & 0x70, 0x30);
        assert_ne!(s.gpio_output_state().output_enable & 64, 0);
        let (mut a, mut b) = (idle(), idle());
        a.restore_state(&m.save_state().unwrap()).unwrap();
        b.restore_state(&s.save_state().unwrap()).unwrap();
        m.run_linked_spi_until(Spi1, &mut s, Spi1, Tick(16))
            .unwrap();
        for t in 8..=16 {
            a.run_linked_spi_until(Spi1, &mut b, Spi1, Tick(t)).unwrap();
        }
        assert_eq!(s.gpio_output_state().output_enable & 64, 0);
        assert!(m.save_state().unwrap() == a.save_state().unwrap());
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
        assert_eq!(
            s.soc_mut().bus_mut().read8(&(), 0x40013030).unwrap(),
            0xa5,
            "mode {mode}"
        );
        assert_eq!(
            m.soc_mut().bus_mut().read8(&(), 0x40013030).unwrap(),
            0x93,
            "mode {mode}"
        );
    }
}

// RM0433 §51. SCK, FS and SD must name the same SAI block.
#[test]
fn sai_endpoint() {
    use mimop::board::BoardSignals as _;
    let mut board = Board::new();
    let name = "audio,ck=PD0,ws=PD4,sdout=PD1,mck=PD15,sai=3A";
    let spec = name.parse().unwrap();
    let wrong = name.replace("3A", "2B");
    assert!(board.attach_bus_component(&wrong.parse().unwrap()).is_err());
    board.attach_bus_component(&spec).unwrap();
    assert!(board.attach_bus_component(&spec).is_err());
    let mut restored = Board::new();
    restored
        .restore_state(&board.save_state().unwrap())
        .unwrap();
    assert_eq!(restored.bus_components()[0].instance, "SAI3A");
    assert_eq!(restored.bus_components()[0].spec.to_string(), name);
    use mimop::bus::BusAccessor;
    let b = restored.soc_mut().bus_mut();
    for (addr, v) in [
        (0x580244f0, 1 << 24),
        (0x58024450, 4 << 6),
        (0x580244e0, 8),
        (0x58020c00, 0x8000020a),
        (0x58020c20, 0x60066),
        (0x58020c24, 6 << 28),
        (0x4001600c, 15 | (1 << 17)),
        (0x40016010, 65536),
        (0x40016020, 0x3210),
        (0x40016004, 0x210080),
    ] {
        b.write32(&(), addr, v).unwrap();
    }
    // RM0433 §51.6.2. Changing the data AF does not restart the divider.
    b.sync(mimop::time::Tick(17));
    let due = b.next_event();
    assert!(b.gpio(PortId::D).af_output(1).is_some());
    b.write32(&(), 0x58020c20, 0x60006).unwrap();
    assert_eq!(b.gpio(PortId::D).af_output(1), None);
    assert_eq!(b.next_event(), due);
    b.write32(&(), 0x58020c20, 0x60066).unwrap();
    assert!(b.gpio(PortId::D).af_output(1).is_some());
    assert_eq!(b.next_event(), due);
    b.sync(mimop::time::Tick(512));
    assert_eq!(b.sai_port(2, 0).unwrap().take().unwrap().value, 0x3210);
    assert!(restored.bus_components()[0].ever_routed);
}
