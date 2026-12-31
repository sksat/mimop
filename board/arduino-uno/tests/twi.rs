use mimop::{
    board::Board,
    board_io::{BoardInput, I2cTransfer},
    state::SaveState,
    time::Tick,
};
use mimop_arduino_uno::ArduinoUno;
fn board() -> ArduinoUno {
    let mut b = ArduinoUno::new();
    let s = b.soc_mut();
    s.load_flash(0, &0xcfffu16.to_le_bytes());
    s.twi.io_write(0xba, 17);
    s.twi.io_write(0xbc, 0xc4);
    b
}
fn request() -> I2cTransfer {
    I2cTransfer {
        bus: 0,
        address: 8,
        write: vec![42],
        read: 1,
        restart: true,
        hz: 100000,
    }
}
#[test]
fn stretch_restart_and_stop() {
    let mut b = board();
    b.i2c_transfer(request()).unwrap();
    b.run_until(Tick(2));
    assert!(b.i2c_transfer(request()).is_err());
    for (at, status) in [
        (1598, 0xf8),
        (1600, 0x60),
        (4000, 0x60),
        (5440, 0x80),
        (5600, 0xa0),
        (7040, 0xa8),
        (8480, 0xc0),
        (8640, 0xf8),
    ] {
        b.run_until(Tick(at));
        assert_eq!(b.soc().twi.status(), status, "at {at}");
        if at == 7040 {
            b.soc_mut().twi.io_write(0xbb, 33);
        }
        if (4000..8640).contains(&at) {
            assert_eq!(
                b.save_state().unwrap(),
                b.fork().unwrap().save_state().unwrap()
            );
            b.soc_mut().twi.io_write(0xbc, 0xc4);
        }
        if at < 8640 {
            assert!(b.take_i2c_result().is_none())
        }
    }
    let result = b.fork().unwrap().take_i2c_result().unwrap();
    assert_eq!(result.acks, [true; 3]);
    assert_eq!(result.bytes, [33]);
}
#[test]
fn host_fraction_and_restore() {
    let mut b = board();
    b.i2c_transfer(I2cTransfer {
        address: 0,
        hz: 333333,
        read: 0,
        ..request()
    })
    .unwrap();
    b.run_until(Tick(200));
    let mut slow = b.fork().unwrap();
    for at in [480, 482, 900, 1330, 1332, 1380] {
        b.run_until(Tick(at));
        while slow.current_tick().0 < at {
            assert!(slow.step_one());
        }
        assert_eq!(b.save_state().unwrap(), slow.save_state().unwrap());
        for x in [&mut b, &mut slow] {
            assert_eq!(
                x.soc().twi.status(),
                match at {
                    480 | 1330 => 0xf8,
                    482 | 900 => 0x70,
                    1332 => 0x90,
                    _ => 0xa0,
                }
            );
            if at == 900 || at == 1332 {
                x.soc_mut().twi.io_write(0xbc, 0xc4);
            }
        }
    }
}
#[test]
fn reset_during_page_write() {
    let mut b = board();
    b.attach_bus_component(&"24c02@0x50,sda=A4,scl=A5".parse().unwrap())
        .unwrap();
    let write = I2cTransfer {
        address: 0x50,
        write: vec![1, 5],
        read: 0,
        ..request()
    };
    b.i2c_transfer(write.clone()).unwrap();
    b.run_until(Tick(4640));
    assert!(b.take_i2c_result().unwrap().acks.iter().all(|a| *a));
    b.i2c_transfer(I2cTransfer {
        write: vec![1, 9],
        ..write
    })
    .unwrap();
    b.run_until(Tick(9120));
    b.soc_mut().external_reset();
    let mut b = b.fork().unwrap();
    b.i2c_transfer(I2cTransfer {
        address: 0x50,
        write: vec![1],
        ..request()
    })
    .unwrap();
    b.run_until(Tick(18000));
    assert_eq!(b.take_i2c_result().unwrap().bytes, [5]);
}

#[test]
fn master_page_program_survives_restore_before_stop() {
    let mut b = board();
    b.attach_bus_component(&"24c02,scl=PC5,sda=PC4".parse().unwrap())
        .unwrap();
    assert!(
        b.attach_bus_component(&"i2c-regs@0x50,scl=A5,sda=A4".parse().unwrap())
            .is_err()
    );
    assert!(
        b.attach_bus_component(&"24c02,scl=A4,sda=A5".parse().unwrap())
            .is_err()
    );
    b.soc_mut().twi.io_write(0xbc, 0xa4);
    b.run_until(Tick(16));
    for (byte, end, status) in [(0xa0, 160, 0x18), (7, 304, 0x28), (42, 448, 0x28)] {
        b.soc_mut().twi.io_write(0xbb, byte);
        b.soc_mut().twi.io_write(0xbc, 0x84);
        b.run_until(Tick(end - 2));
        b = b.fork().unwrap();
        b.run_until(Tick(end));
        assert_eq!(b.soc().twi.status(), status);
    }
    b.soc_mut().twi.io_write(0xbc, 0x94);
    b.run_until(Tick(462));
    let mut b = b.fork().unwrap();
    let read = I2cTransfer {
        address: 0x50,
        write: vec![7],
        ..request()
    };
    assert!(b.i2c_transfer(read.clone()).is_err());
    b.run_until(Tick(464));
    b.i2c_transfer(read).unwrap();
    b.run_until(Tick(6704));
    assert_eq!(b.take_i2c_result().unwrap().bytes, [42]);
}

// DS40002061B §22.8. Equal SLA and data prefixes reach the target once.
#[test]
fn host_data_arbitration() {
    let mut b = board();
    for v in [0x88, 0x7f] {
        b.i2c_transfer(I2cTransfer {
            write: vec![1, v],
            read: 0,
            ..request()
        })
        .unwrap();
    }
    for (tick, data) in [(1600, 16), (3040, 1), (4480, 0x7f)] {
        b.run_until(Tick(tick));
        assert_eq!(b.soc().twi.io_read(0xbb), Some(data));
        b = b.fork().unwrap();
        b.soc_mut().twi.io_write(0xbc, 0xc4);
    }
    b.run_until(Tick(4640));
    assert_eq!(b.take_i2c_result().unwrap().acks, [true; 2]);
    assert_eq!(b.take_i2c_result().unwrap().acks, [true; 3]);
}
