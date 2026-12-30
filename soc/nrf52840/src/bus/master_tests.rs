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
                assert!(b.write32(&(), base + 0x540, 1).is_err());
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
