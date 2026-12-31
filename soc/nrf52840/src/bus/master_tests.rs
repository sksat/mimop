use super::*;
use mimop::components::{i2c_target::*, spi_target::*, st7789::Display};
const M: u32 = 0x40003000;
fn program(b: &mut Bus, regs: &[(u32, u32)]) {
    for &(o, v) in regs {
        b.write32(&(), M + o, v).unwrap()
    }
}
fn finish(b: &mut Bus) {
    for _ in 0..32 {
        let Some(t) = b.next_event() else { return };
        b.advance(t.0);
        assert_eq!(b.failure, None)
    }
    panic!("transfer did not stop")
}
#[test]
fn jedec() {
    let mut b = Bus::default();
    b.master[0].spi.attach_routed(
        SpiComponent::nor(),
        None,
        SpiRoute {
            sck: 2,
            mosi: Some(3),
            miso: Some(4),
        },
    );
    b.ram[0] = 0x9f;
    program(
        &mut b,
        &[
            (0x508, 2),
            (0x50c, 3),
            (0x510, 4),
            (0x500, 7),
            (0x544, RAM),
            (0x548, 1),
            (0x534, RAM + 4),
            (0x538, 4),
            (16, 1),
        ],
    );
    b.advance(b.next_event().unwrap().0);
    assert_eq!(b.read32(&(), M + 0x120).unwrap(), 1);
    assert_eq!(b.read32(&(), M + 0x118).unwrap(), 0);
    finish(&mut b);
    assert_eq!(&b.ram[5..8], &[0xef, 0x40, 0x15]);
}
#[test]
fn repeated_start() {
    let mut b = Bus::default();
    b.master[0].i2c.attach_routed(
        I2cComponent::eeprom24(80, 256, 8, 1),
        I2cRoute { scl: 2, sda: 3 },
    );
    b.ram[..2].copy_from_slice(&[17, 42]);
    program(
        &mut b,
        &[
            (0x508, 2),
            (0x50c, 3),
            (0x500, 6),
            (0x588, 80),
            (0x544, RAM),
            (0x548, 2),
            (0x200, 512),
            (8, 1),
        ],
    );
    finish(&mut b);
    program(
        &mut b,
        &[
            (0x548, 1),
            (0x534, RAM + 5),
            (0x538, 1),
            (0x200, 128 | 4096),
            (8, 1),
        ],
    );
    finish(&mut b);
    assert_eq!(b.ram[5], 42);
    program(&mut b, &[(0x588, 81), (8, 1)]);
    finish(&mut b);
    assert_eq!(b.read32(&(), M + 0x4c4).unwrap(), 2);
}
#[test]
fn panel() {
    let mut b = Bus::default();
    b.master[0].spi.attach_routed(
        SpiComponent::St7789(Box::new(Display::new([4, 5, 6], 2, 2))),
        None,
        SpiRoute {
            sck: 2,
            mosi: Some(3),
            miso: None,
        },
    );
    b.drive = 96;
    b.level = 96;
    b.inputs();
    program(&mut b, &[(0x508, 2), (0x50c, 3), (0x500, 1)]);
    for (data, cmd) in [
        (false, 0x11),
        (false, 0x29),
        (false, 0x3a),
        (true, 0x55),
        (false, 0x2c),
        (true, 0xf8),
        (true, 0),
    ] {
        b.drive = 112;
        b.level = 96 | (u64::from(data) << 4);
        b.inputs();
        program(&mut b, &[(0x51c, cmd)]);
        finish(&mut b)
    }
    let SpiComponent::St7789(d) = &b.master[0].spi.components()[0].model else {
        panic!()
    };
    assert!(d.frame().display_on);
    assert_eq!(&d.frame().rgb888[..3], &[255, 0, 0])
}

#[test]
fn legacy_twi() {
    let mut b = Bus::default();
    b.master[0].i2c.attach(I2cComponent::register_file(80));
    program(&mut b, &[(0x500, 5), (0x588, 80), (8, 1), (0x51c, 1)]);
    finish(&mut b);
    program(&mut b, &[(0x51c, 42)]);
    finish(&mut b);
    program(&mut b, &[(20, 1), (8, 1), (0x51c, 1)]);
    finish(&mut b);
    program(&mut b, &[(0x200, 2), (0, 1)]);
    finish(&mut b);
    assert_eq!(b.read32(&(), M + 0x518).unwrap(), 42);
}
#[test]
fn spim_suspend() {
    let mut b = Bus::default();
    program(
        &mut b,
        &[(0x500, 7), (0x544, RAM), (0x548, 2), (16, 1), (28, 1)],
    );
    assert_eq!(b.next_event(), None);
    program(&mut b, &[(32, 1)]);
    finish(&mut b);
    assert_eq!(b.read32(&(), M + 0x54c).unwrap(), 2);
}

#[test]
fn instance_specific_modes() {
    for (i, base) in MASTER.into_iter().enumerate() {
        for mode in [1, 5, 6, 7] {
            let mut b = Bus::default();
            let supported = match mode {
                1 => i < 3,
                5 | 6 => i < 2,
                _ => true,
            };
            assert_eq!(b.write32(&(), base + 0x500, mode).is_ok(), supported);
            if supported && mode == 7 {
                assert_eq!(b.write32(&(), base + 0x524, 0x14000000).is_ok(), i == 3);
                b.write32(&(), base + 0x540, 1).unwrap();
                assert!(b.write32(&(), base + 0x540, 2).is_err());
                assert!(b.failure.take().unwrap().contains("EasyDMA list"));
                if i == 3 {
                    assert!(b.write32(&(), base + 0x56c, 1).is_err());
                    assert!(b.failure.unwrap().contains("DCX"))
                }
            }
        }
    }
}

/// Drivers stop an empty transfer themselves: LASTTX and LASTRX need a last byte.
#[test]
fn an_empty_transfer_probes_the_address() {
    for (address, start, error) in [(80, 8, 0), (81, 8, 2), (80, 0, 0), (81, 0, 2)] {
        let mut b = Bus::default();
        b.master[0].i2c.attach_routed(
            I2cComponent::eeprom24(80, 256, 8, 1),
            I2cRoute { scl: 2, sda: 3 },
        );
        program(
            &mut b,
            &[
                (0x508, 2),
                (0x50c, 3),
                (0x500, 6),
                (0x588, address),
                (0x544, RAM),
                (0x534, RAM),
                (start, 1),
                (20, 1),
            ],
        );
        assert_eq!(b.read32(&(), M + 0x104).unwrap(), 0);
        finish(&mut b);
        for (o, v) in [
            (0x104, 1),
            (0x124, u32::from(error != 0)),
            (0x4c4, error),
            (0x15c, 0),
            (0x160, 0),
        ] {
            assert_eq!(b.read32(&(), M + o).unwrap(), v, "{address} {start} {o:x}");
        }
    }
}

// nRF52840 PS, SPIS — Semaphore, EasyDMA and STATUS.
#[test]
fn spis_handover_and_ignored_frame() {
    use mimop::board_io::{InputError, SpiTransfer};
    for config in 0..8 {
        let mut b = Bus::default();
        b.ram[0] = 0x12;
        program(
            &mut b,
            &[
                (0x554, config),
                (0x55c, 0xaa),
                (0x5c0, 0xbb),
                (0x500, 2),
                (0x534, RAM + 4),
                (0x538, 1),
                (0x544, RAM),
                (0x548, 1),
            ],
        );
        let x = SpiTransfer {
            bus: 0,
            words: vec![0x31, 0x32],
            hz: 1_000_000,
        };
        for bus in 3..=6 {
            let x = SpiTransfer { bus, ..x.clone() };
            assert!(matches!(
                b.spi_transfer(x),
                Err(InputError::InvalidArgument(_))
            ));
        }
        b.spi_transfer(x.clone()).unwrap();
        finish(&mut b);
        assert_eq!(b.host.spi.pop_front().unwrap().words, [Some(0xaa); 2]);
        assert_eq!(b.read32(&(), M + 0x104).unwrap(), 0);
        program(&mut b, &[(0x28, 1)]);
        b.spi_transfer(x).unwrap();
        b.advance(b.now + 512);
        assert_eq!(b.read32(&(), M + 0x110).unwrap(), 1);
        program(&mut b, &[(0x24, 1)]);
        assert_eq!(b.read32(&(), M + 0x400).unwrap(), 3);
        finish(&mut b);
        assert_eq!(
            b.host.spi.pop_front().unwrap().words,
            [Some(0x12), Some(0xbb)]
        );
        assert_eq!(b.ram[4], 0x31);
        for (o, v) in [
            (0x104, 1),
            (0x128, 1),
            (0x400, 1),
            (0x440, 3),
            (0x53c, 1),
            (0x54c, 1),
        ] {
            assert_eq!(b.read32(&(), M + o).unwrap(), v);
        }
        program(&mut b, &[(0x440, 1), (0x500, 0), (0x500, 7)]);
        assert!(b.write32(&(), M + 0x500, 2).is_err());
    }
}

// nRF52840 PS, TWIS — Address matching, Read and write sequences, SHORTS and ERRORSRC.
#[test]
fn twis_repeated_start_stretches() {
    use mimop::board_io::I2cTransfer;
    let mut b = Bus::default();
    program(
        &mut b,
        &[
            (0x588, 22),
            (0x58c, 23),
            (0x594, 3),
            (0x200, 1 << 14),
            (0x500, 9),
            (0x534, RAM),
            (0x538, 1),
            (0x544, RAM),
            (0x548, 1),
            (0x5c0, 0xee),
        ],
    );
    b.i2c_transfer(I2cTransfer {
        bus: 0,
        address: 23,
        write: vec![42],
        read: 2,
        restart: true,
        hz: 100000,
    })
    .unwrap();
    finish(&mut b);
    assert_eq!(b.read32(&(), M + 0x4d4).unwrap(), 1);
    assert_eq!(b.read32(&(), M + 0x164).unwrap(), 1);
    program(&mut b, &[(0x30, 1)]);
    finish(&mut b);
    assert_eq!(b.read32(&(), M + 0x168).unwrap(), 1);
    program(&mut b, &[(0x34, 1)]);
    assert!(b.next_event().is_none());
    program(&mut b, &[(32, 1)]);
    finish(&mut b);
    let r = b.host.i2c.pop_front().unwrap();
    assert_eq!(r.acks, [true; 3]);
    assert_eq!(r.bytes, [42, 0xee]);
    for (o, v) in [(0x104, 1), (0x124, 1), (0x14c, 1), (0x150, 1), (0x4d0, 8)] {
        assert_eq!(b.read32(&(), M + o).unwrap(), v);
    }
}

// nRF52840 PS, SPIS — Transaction sequence and CONFIG, SPIM — Pin configuration.
#[test]
fn csn_frames_wired_spi() {
    for mode in 0..8 {
        let mut b = Bus {
            serial_wires: vec![[2, 12], [3, 13], [4, 14], [5, 15]],
            drive: 32,
            level: 32,
            ..Default::default()
        };
        b.inputs();
        b.ram[0] = 0x12;
        b.ram[1] = 0x34;
        for (o, v) in [
            (0x508, 12),
            (0x50c, 14),
            (0x510, 13),
            (0x514, 15),
            (0x554, mode),
            (0x500, 2),
            (0x200, 4),
            (0x534, RAM + 2),
            (0x538, 1),
            (0x544, RAM + 1),
            (0x548, 1),
            (0x28, 1),
        ] {
            b.write32(&(), MASTER[1] + o, v).unwrap();
        }
        b.level = 0;
        b.inputs();
        program(
            &mut b,
            &[
                (0x508, 2),
                (0x50c, 3),
                (0x510, 4),
                (0x554, mode ^ 1),
                (0x500, 7),
                (0x534, RAM + 3),
                (0x538, 1),
                (0x544, RAM),
                (0x548, 1),
                (16, 1),
            ],
        );
        finish(&mut b);
        assert_eq!(&b.ram[2..4], &[0x48, 0x2c]);
        assert_eq!(b.read32(&(), MASTER[1] + 0x104).unwrap(), 0);
        b.level = 32;
        b.inputs();
        assert_eq!(b.read32(&(), MASTER[1] + 0x104).unwrap(), 1);
        assert_eq!(b.read32(&(), MASTER[1] + 0x128).unwrap(), 1);
    }
}

// nRF52840 PS, TWIS — Clock stretching, TWIM — ERRORSRC.DNACK.
#[test]
fn twim_waits_for_twis() {
    let mut b = Bus {
        serial_wires: vec![[2, 12], [3, 13]],
        ..Default::default()
    };
    b.ram[0] = 42;
    for (o, v) in [
        (0x508, 12),
        (0x50c, 13),
        (0x588, 13),
        (0x594, 1),
        (0x500, 9),
        (0x534, RAM + 2),
        (0x538, 1),
    ] {
        b.write32(&(), MASTER[1] + o, v).unwrap();
    }
    program(
        &mut b,
        &[
            (0x508, 2),
            (0x50c, 3),
            (0x500, 6),
            (0x588, 13),
            (0x544, RAM),
            (0x548, 2),
            (8, 1),
        ],
    );
    finish(&mut b);
    assert_eq!(b.read32(&(), MASTER[1] + 0x164).unwrap(), 1);
    assert_eq!(b.read32(&(), M + 0x54c).unwrap(), 0);
    b.write32(&(), MASTER[1] + 0x30, 1).unwrap();
    finish(&mut b);
    assert_eq!(b.ram[2], 42);
    assert_eq!(b.read32(&(), MASTER[1] + 0x4d0).unwrap(), 5);
    assert_eq!(b.read32(&(), M + 0x4c4).unwrap(), 4);
    program(&mut b, &[(20, 1)]);
    assert_eq!(b.read32(&(), MASTER[1] + 0x104).unwrap(), 1);
}

// nRF52840 PS, EasyDMA — Array list, SPIM and TWIM — RXD.LIST and TXD.LIST.
#[test]
fn array_list_uses_consecutive_buffers() {
    for mode in [6, 7] {
        let mut b = Bus::default();
        b.master[0].i2c.attach(I2cComponent::register_file(42));
        program(
            &mut b,
            &[
                (0x588, 42),
                (0x500, mode),
                (0x534, RAM),
                (0x538, 2),
                (0x540, 1),
                (0x544, RAM + 4),
                (0x548, 1),
                (0x550, 1),
            ],
        );
        for _ in 0..2 {
            if mode == 6 {
                program(&mut b, &[(0x200, 128 | 4096), (8, 1)]);
            } else {
                program(&mut b, &[(16, 1)]);
            }
            finish(&mut b);
        }
        assert_eq!(b.read32(&(), M + 0x534).unwrap(), RAM + 4);
        assert_eq!(b.read32(&(), M + 0x544).unwrap(), RAM + 6);
        assert_eq!(b.read32(&(), M + 0x53c).unwrap(), 2);
    }
}

// nRF52840 PS, TWIM — Clock stretching.
#[test]
fn delayed_ack_extends_the_byte_deadline() {
    use mimop::components::{
        external::Component,
        i2c_target::{I2cComponent, I2cTarget},
    };
    #[derive(Debug, Clone)]
    struct Slow;
    impl Component for Slow {
        fn id(&self) -> &str {
            "slow"
        }
        fn pins(&self) -> Vec<(mimop::bus_component::BusSignal, String)> {
            vec![]
        }
    }
    impl I2cTarget for Slow {
        fn address(&self) -> u8 {
            85
        }
        fn start(&mut self) {}
        fn stop(&mut self) {}
        fn write(&mut self, _: u8) -> bool {
            true
        }
        fn read(&mut self) -> u8 {
            42
        }
        fn stretch_cycles(&mut self) -> u32 {
            100
        }
    }
    let mut b = Bus::default();
    b.master[0].i2c.attach(I2cComponent::Custom(Box::new(Slow)));
    program(
        &mut b,
        &[
            (0x500, 6),
            (0x588, 85),
            (0x534, RAM),
            (0x538, 1),
            (0x200, 4096),
            (0, 1),
        ],
    );
    b.advance(2304);
    assert_eq!(b.next_event(), Some(Tick(4708)));
    finish(&mut b);
    assert_eq!(b.ram[0], 42);
}
// nRF52840 PS, SPIM — Hardware chip select, IFTIMING.CSNDUR and DCXCNT.
#[test]
fn command_then_data_and_csn_hold() {
    for pol in 0..2 {
        let mut b = Bus::default();
        let base = MASTER[3];
        for (o, v) in [
            (0x514, 4),
            (0x56c, 5),
            (0x570, 1),
            (0x564, 6),
            (0x568, pol),
            (0x524, 0x14000000),
            (0x544, RAM),
            (0x548, 2),
            (0x500, 7),
        ] {
            b.write32(&(), base + o, v).unwrap();
        }
        let active = (pol as u64) << 4;
        assert_eq!(b.pads & 16, active ^ 16);
        b.write32(&(), base + 16, 1).unwrap();
        assert_eq!(b.pads & 48, active);
        b.advance(21);
        assert_eq!(b.pads & 48, active);
        b.advance(22);
        assert_eq!(b.pads & 48, active | 32);
        b.advance(38);
        assert_eq!(b.pads & 16, active);
        b.advance(44);
        assert_eq!(b.pads & 16, active ^ 16);
        b.write32(&(), base + 16, 1).unwrap();
        assert_eq!(b.pads & 16, active ^ 16);
        b.advance(50);
        assert_eq!(b.pads & 48, active);
    }
}

// nRF52840 PS, TWIS — Write followed by read, SUSPEND and RESUME.
#[test]
fn wired_restart_and_clock_release() {
    let mut b = Bus {
        serial_wires: vec![[2, 12], [3, 13]],
        pullups: (1 << 12) | (1 << 2),
        ..Default::default()
    };
    b.inputs();
    b.ram[0] = 0x23;
    for (o, v) in [
        (0x508, 12),
        (0x50c, 13),
        (0x588, 17),
        (0x594, 1),
        (0x500, 9),
        (0x534, RAM + 1),
        (0x538, 1),
        (0x544, RAM + 1),
        (0x548, 1),
        (0x200, 1 << 14),
        (0x30, 1),
    ] {
        b.write32(&(), MASTER[1] + o, v).unwrap()
    }
    program(
        &mut b,
        &[
            (0x508, 2),
            (0x50c, 3),
            (0x500, 6),
            (0x588, 17),
            (0x544, RAM),
            (0x548, 1),
            (0x534, RAM + 2),
            (0x538, 1),
            (0x200, 128 | 4096),
            (8, 1),
        ],
    );
    finish(&mut b);
    assert_eq!(b.ram[1], 0x23);
    assert_eq!(b.read32(&(), MASTER[1] + 0x104).unwrap(), 0);
    assert_eq!(b.pads & ((1 << 12) | (1 << 2)), 0);
    b.write32(&(), MASTER[1] + 0x34, 1).unwrap();
    assert_eq!(b.next_event(), None);
    b.write32(&(), MASTER[1] + 32, 1).unwrap();
    assert_ne!(b.pads & 4, 0);
    finish(&mut b);
    assert_eq!(b.ram[2], 0x23);
    assert_eq!(b.read32(&(), MASTER[1] + 0x104).unwrap(), 1);
}

// nRF52840 PS, SPIM — END_START, SPIS — Semaphore and END_ACQUIRE.
#[test]
fn spim3_selects_spis_for_each_list_entry() {
    let mut b = Bus {
        serial_wires: vec![[2, 12], [3, 13], [4, 14], [5, 15]],
        ..Default::default()
    };
    b.ram[..4].copy_from_slice(&[31, 32, 41, 42]);
    for (o, v) in [
        (0x508, 2),
        (0x50c, 3),
        (0x510, 4),
        (0x514, 5),
        (0x524, 0x14000000),
        (0x544, RAM),
        (0x548, 1),
        (0x550, 1),
        (0x534, RAM + 4),
        (0x538, 1),
        (0x540, 1),
        (0x200, 1 << 17),
        (0x500, 7),
    ] {
        b.write32(&(), MASTER[3] + o, v).unwrap()
    }
    program(
        &mut b,
        &[
            (0x508, 12),
            (0x50c, 14),
            (0x510, 13),
            (0x514, 15),
            (0x500, 2),
            (0x544, RAM + 2),
            (0x548, 1),
            (0x550, 1),
            (0x534, RAM + 6),
            (0x538, 1),
            (0x540, 1),
            (0x28, 1),
        ],
    );
    b.write32(&(), MASTER[3] + 16, 1).unwrap();
    b.advance(20);
    assert_eq!(b.read32(&(), M + 0x104).unwrap(), 1);
    b.write32(&(), MASTER[3] + 0x200, 0).unwrap();
    program(&mut b, &[(0x104, 0), (0x200, 4)]);
    finish(&mut b);
    assert_eq!(&b.ram[4..8], &[41, 42, 31, 32]);
    assert_eq!(b.read32(&(), M + 0x128).unwrap(), 1);
}

// nRF52840 PS, TWIM — Clock stretching.
#[test]
fn scl_low_preserves_elapsed_clocks() {
    let mut b = Bus::default();
    b.master[0].i2c.attach(I2cComponent::register_file(42));
    program(
        &mut b,
        &[
            (0x508, 2),
            (0x50c, 3),
            (0x500, 6),
            (0x588, 42),
            (0x534, RAM),
            (0x538, 1),
            (0x200, 4096),
            (0, 1),
        ],
    );
    b.advance(2500);
    b.drive = 4;
    b.inputs();
    assert_eq!(b.next_event(), None);
    b.advance(3500);
    b.drive = 0;
    b.inputs();
    assert_eq!(b.next_event(), Some(Tick(5608)));
    finish(&mut b);
    assert_eq!(b.read32(&(), M + 0x104).unwrap(), 1);
}

// nRF52840 PS, Peripheral interface — Shared resources and SPIM — Pin configuration.
#[test]
fn spis_csn_does_not_enable_hardware_csn_on_spim0() {
    let mut b = Bus::default();
    program(
        &mut b,
        &[
            (0x514, 5),
            (0x500, 2),
            (0x500, 0),
            (0x500, 7),
            (0x544, RAM),
            (0x548, 1),
            (16, 1),
        ],
    );
    assert_eq!(b.next_event(), Some(Tick(2048)));
    finish(&mut b);
    assert_eq!(b.now, 2048);
}

// nRF52840 PS, SPIS — SPI modes, eight clocks per byte.
#[test]
fn host_clock_does_not_round_each_byte() {
    let mut b = Bus::default();
    program(&mut b, &[(0x500, 2)]);
    b.spi_transfer(mimop::board_io::SpiTransfer {
        bus: 0,
        words: vec![0; 3],
        hz: 3_000_000,
    })
    .unwrap();
    finish(&mut b);
    assert_eq!(b.now, 512);
}

// nRF52840 PS, SPIS — Pin configuration and transaction sequence.
#[test]
fn reject_contention_instead_of_choosing_a_responder() {
    let mut b = Bus {
        drive: 1 << 5,
        level: 1 << 5,
        ..Default::default()
    };
    b.inputs();
    for base in [MASTER[1], MASTER[2]] {
        for (o, v) in [(0x508, 2), (0x50c, 4), (0x514, 5), (0x500, 2)] {
            b.write32(&(), base + o, v).unwrap();
        }
    }
    b.level = 0;
    b.inputs();
    program(
        &mut b,
        &[
            (0x508, 2),
            (0x510, 4),
            (0x500, 7),
            (0x534, RAM),
            (0x538, 1),
            (16, 1),
        ],
    );
    b.advance(2048);
    assert!(b.failure.unwrap().contains("multiple SPIS"));
}
