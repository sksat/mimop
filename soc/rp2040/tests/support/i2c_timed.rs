use mimop_core::{board_io::I2cTransfer, state::SaveState, time::Tick};
use mimop_peripheral_ip::i2c_device::I2cDeviceModel;

#[test]
fn mid_transfer_restore_matches_steps() {
    let mut s = System::new();
    s.periph
        .i2c_bus
        .port(0)
        .attach(I2cDeviceModel::eeprom24(80, 256, 8, 1));
    s.periph
        .i2c_bus
        .input(
            0,
            125,
            I2cTransfer {
                bus: 0,
                address: 80,
                write: vec![3],
                read: 2,
                restart: true,
                hz: 31,
            },
        )
        .unwrap();
    for split in [1, 43, 81, 127, 170, 220] {
        s.run_until(Tick(split));
        let snapshot = s.save_state().unwrap();
        let mut stepped = System::new();
        stepped.restore_state(&snapshot).unwrap();
        for _ in split..250 {
            stepped.step_one();
        }
        let mut batch = System::new();
        batch.restore_state(&snapshot).unwrap();
        batch.run_until(Tick(250));
        assert_eq!(batch.periph.i2c_bus.result().unwrap().bytes, [255, 255]);
        stepped.periph.i2c_bus.result().unwrap();
        assert!(
            stepped.save_state().unwrap() == batch.save_state().unwrap(),
            "split {split}"
        );
    }
}

fn example(name: &str, expected: &str) {
    let Some(elf) =
        mimop_testkit::firmware::build_rp2350_pio(env!("CARGO_MANIFEST_DIR"), BOARD, name)
    else {
        return;
    };
    let mut s = System::new();
    s.load_elf(&elf).unwrap();
    if name == "slave_mem_i2c" {
        s.periph.i2c_bus.wire([4, 5, 6, 7]).unwrap()
    } else {
        s.periph
            .i2c_bus
            .port(0)
            .attach(I2cDeviceModel::eeprom24(80, 256, 8, 1));
    }
    let mut output = Vec::new();
    for i in 1..=250 {
        s.run_until(Tick(i * 100000));
        output.extend(s.periph.uart0.drain_tx());
        if String::from_utf8_lossy(&output).contains(expected) {
            return;
        }
    }
    panic!(
        "{}: {} at {:?}, {:?}, {:?}",
        name,
        String::from_utf8_lossy(&output),
        s.current_tick,
        s.halt_reason(),
        s.periph.i2c_bus
    );
}

#[test]
fn sdk_slave_mem() {
    example("slave_mem_i2c", "Read  at 0x05: ', I2C slave! - 0x00'")
}
#[test]
fn sdk_bus_scan() {
    example("bus_scan", "50 @  .  .")
}
