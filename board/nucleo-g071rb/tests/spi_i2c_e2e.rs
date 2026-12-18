use essiun_core::{assert_dsl::MemWidth, board::BoardSystem, state::SaveState, time::Tick};
use essiun_nucleo_g071rb::NucleoG071rbSystem as Board;
use essiun_stm32g071::{
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId::I2c1},
    spi::{SpiDeviceModel, SpiId::Spi1},
};
use essiun_testkit::firmware::build_m0plus_asm;

#[test]
fn serial_firmware() {
    let Some(elf) = build_m0plus_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo") else {
        return;
    };
    let make = || {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b.attach_spi_device(Spi1, SpiDeviceModel::register_file(), Some((PortId::A, 4)));
        b.attach_i2c_device(I2c1, I2cDeviceModel::eeprom24(80, 256, 8, 1));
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
            let SpiDeviceModel::RegisterFile { command, .. } = &b.spi_port(Spi1).devices()[0].model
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
                b.i2c_port(I2c1).devices()[0],
                I2cDeviceModel::Eeprom24 {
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
    let SpiDeviceModel::RegisterFile { regs, .. } = &b.spi_port(Spi1).devices()[0].model else {
        panic!()
    };
    assert_eq!(regs[0][..3], [17, 34, 51]);
    let I2cDeviceModel::Eeprom24 { memory, .. } = &b.i2c_port(I2c1).devices()[0] else {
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
