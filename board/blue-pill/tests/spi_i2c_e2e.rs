use essiun_blue_pill::BluePillSystem;
use essiun_core::{board::BoardSystem, state::SaveState, time::Tick};
use essiun_stm32f103::{
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId},
    memory_map::*,
    spi::{SpiDeviceModel, SpiId},
};

fn board(elf: &[u8]) -> BluePillSystem {
    let mut b = BluePillSystem::new();
    b.load_elf(elf).unwrap();
    b.attach_spi_device(
        SpiId::One,
        SpiDeviceModel::register_file(),
        Some((PortId::A, 4)),
    );
    b.attach_i2c_device(I2cId::One, I2cDeviceModel::eeprom24(80, 256, 8, 1));
    b
}

#[test]
fn polling_interrupt_and_dma_replay() {
    let Some(elf) =
        essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo")
    else {
        return;
    };
    let run = |chunk: u64, restore: bool| {
        let mut b = board(&elf);
        for end in [25, 1500, 40000] {
            while b.current_tick().0 < end {
                if chunk == 0 {
                    assert!(b.step_one(), "{:?}", b.halt_reason());
                } else {
                    b.run_until(Tick(end.min(b.current_tick().0 + chunk)));
                    assert!(!b.is_halted(), "{:?}", b.halt_reason());
                }
            }
            if restore && end < 40000 {
                let bytes = b.save_state().unwrap();
                b = BluePillSystem::new();
                b.restore_state(&bytes).unwrap();
            }
        }
        let word = |offset| b.soc().peek(SRAM_BASE + offset, 4).unwrap();
        assert_eq!(word(28), 1, "{:x?}", b.snapshot());
        assert_eq!(word(0), 0x563412);
        assert_eq!(word(4), 0x12);
        assert_eq!(word(8), 0x56341200);
        assert_eq!(word(12), 0x11);
        assert_eq!(word(16), 0x2211);
        assert_eq!(word(20), 0x44332211);
        assert_eq!(word(24), 0x44332211);
        let SpiDeviceModel::RegisterFile { regs, .. } = &b.spi_port(SpiId::One).devices()[0].model
        else {
            panic!()
        };
        assert_eq!(&regs[0][..3], &[0x12, 0x34, 0x56]);
        let I2cDeviceModel::Eeprom24 {
            memory, pointer, ..
        } = &b.i2c_port(I2cId::One).devices()[0]
        else {
            panic!()
        };
        assert_eq!(&memory[..4], &[17, 34, 51, 68]);
        assert_eq!(*pointer, 4);
        b.snapshot()
    };
    let reference = run(0, false);
    for chunk in [1, 37, 40000] {
        assert_eq!(run(chunk, false), reference);
    }
    assert_eq!(run(997, true), reference);
}

#[test]
fn frame_and_eeprom_stop_ticks() {
    let Some(elf) =
        essiun_testkit::firmware::build_m3_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo")
    else {
        return;
    };
    let mut b = board(&elf);
    // Each SRAM marker immediately precedes the MMIO store starting the phase.
    let scl = 2 * 40;
    for (marker, reg, mask, cycles, expected) in [
        (1, SPI1_BASE + 8, 128, 8 * 2, 0),
        (2, I2C1_BASE + 20, 1, scl, 1),
        (3, I2C1_BASE + 20, 2, 9 * scl, 2),
        // EEPROM offset and four data bytes are pipelined without idle SCL periods.
        (4, I2C1_BASE + 20, 4, 5 * 9 * scl, 4),
        (5, I2C1_BASE + 24, 2, scl, 0),
    ] {
        while b.soc().peek(SRAM_BASE + 32, 4) != Some(marker) {
            assert!(b.current_tick().0 < 10000 && b.step_one());
        }
        let end = b.current_tick().0 + cycles;
        b.run_until(Tick(end - 1));
        assert_ne!(b.soc_mut().cpu_read32(reg).unwrap() & mask, expected);
        b.run_until(Tick(end));
        assert_eq!(b.soc_mut().cpu_read32(reg).unwrap() & mask, expected);
    }
}
