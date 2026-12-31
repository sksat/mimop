use mimop::{
    board::Board,
    board_io::{BoardInput, BoardSignals, I2cTransfer},
    time::Tick,
};
use mimop_arduino_uno::ArduinoUno;

fn sketch(name: &str) -> Option<ArduinoUno> {
    let hex = mimop_testkit::firmware::build_pio_hex(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../soc/atmega328p"),
        name,
    )?;
    let mut b = ArduinoUno::new();
    b.load_firmware(&hex).unwrap();
    Some(b)
}
fn transfer(address: u8, write: &[u8], read: u32) -> I2cTransfer {
    I2cTransfer {
        bus: 0,
        address,
        write: write.to_vec(),
        read,
        restart: false,
        hz: 400_000,
    }
}
#[test]
fn slave_receiver() {
    let Some(mut b) = sketch("slave_receiver") else {
        return;
    };
    b.run_until(Tick(20_000));
    b.i2c_transfer(transfer(8, &[b'x', 42], 0)).unwrap();
    b.run_until(Tick(200_000));
    assert_eq!(b.take_i2c_result().unwrap().acks, [true; 3]);
    assert_eq!(b.drain_uart_tx(0), b"x42\r\n");
}
#[test]
fn slave_sender() {
    let Some(mut b) = sketch("slave_sender") else {
        return;
    };
    b.run_until(Tick(20_000));
    b.i2c_transfer(transfer(8, &[], 6)).unwrap();
    b.run_until(Tick(100_000));
    assert_eq!(b.take_i2c_result().unwrap().bytes, b"hello ");
}
#[test]
fn master_reader() {
    let Some(mut b) = sketch("master_reader") else {
        return;
    };
    b.attach_bus_component(&"i2c-regs@0x08,scl=PC5,sda=PC4".parse().unwrap())
        .unwrap();
    // Preload the register file while the CPU is still in startup code.
    b.i2c_transfer(I2cTransfer {
        hz: 1_000_000,
        ..transfer(8, b"\0hello ", 0)
    })
    .unwrap();
    b.run_until(Tick(1184));
    assert_eq!(b.take_i2c_result().unwrap().acks, [true; 8]);
    b.i2c_transfer(transfer(8, &[0], 0)).unwrap();
    b.run_until(Tick(200_000));
    assert_eq!(b.drain_uart_tx(0), b"hello ");
}
#[test]
fn wire_sensor_reads_eeprom() {
    let Some(mut b) = sketch("wire_sensor") else {
        return;
    };
    b.attach_bus_component(&"24c02@0x68,scl=PC5,sda=PC4".parse().unwrap())
        .unwrap();
    b.i2c_transfer(transfer(0x68, &[0, 0xab, 0xcd], 0)).unwrap();
    b.run_until(Tick(300_000));
    assert_eq!(b.drain_uart_tx(0), b"ABCD\r\n");
}

// DS40002061B §§9.9, 9.11. Stop exactly at each clock_prescale_set.
#[test]
fn prescaler_and_clko() {
    let Some(mut b) = sketch("prescale") else {
        return;
    };
    for hz in [2_000_000, 16_000_000] {
        b.run_until_clock_change(Tick(100000));
        assert_eq!(b.sys_clk_hz(), hz);
    }
    let mut b = ArduinoUno::new();
    b.soc_mut().flash_controller.fuses.low = 0xbf;
    b.soc_mut().load_flash(0, &0xcfffu16.to_le_bytes());
    assert!(b.step_one());
    assert_eq!(b.current_tick(), Tick(4));
    assert_eq!(b.sys_clk_hz(), 32_000_000);
    assert_eq!(b.gpio_output_state().output_enable & 1, 1);
    assert_eq!(
        b.gpio_step_edges()
            .iter()
            .map(|e| (e.0, e.1 & 1))
            .collect::<Vec<_>>(),
        [(1, 1), (2, 0), (3, 1)]
    );
}
