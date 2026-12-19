mod common;
use common::*;
use essiun_core::state::SaveState;
use essiun_stm32h743::{
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId::*},
    spi::{SpiDeviceModel, SpiId::*},
};

#[test]
fn serial_firmware() {
    let Some(mut b) = boot("spi_i2c_demo") else {
        return;
    };
    b.attach_spi_device(Spi1, SpiDeviceModel::register_file(), Some((PortId::A, 4)));
    for id in [Spi4, Spi6] {
        b.attach_spi_device(id, SpiDeviceModel::Loopback, None);
    }
    for id in [I2c1, I2c4] {
        b.attach_i2c_device(id, I2cDeviceModel::eeprom24(0x50, 256, 8, 1));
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
    let SpiDeviceModel::RegisterFile { regs, command } = &b.spi_port(Spi1).devices()[0].model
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
        let I2cDeviceModel::Eeprom24 { memory, .. } = &b.i2c_port(id).devices()[0] else {
            panic!()
        };
        assert_eq!(&memory[index..index + data.len()], data);
    }
}
