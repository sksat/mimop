use essiun_core::{board::BoardSystem, state::SaveState, time::Tick};
use essiun_nucleo_l476rg::NucleoL476rgSystem as Board;
use essiun_stm32l476::{
    gpio::PortId,
    i2c::{I2cDeviceModel, I2cId::I2c1},
    memory_map::*,
    spi::{SpiDeviceModel, SpiId::Spi1},
};

#[test]
fn register_file_and_eeprom() {
    let Some(elf) =
        essiun_testkit::firmware::build_l476_asm(env!("CARGO_MANIFEST_DIR"), "spi_i2c_demo")
    else {
        return;
    };
    let boot = || {
        let mut b = Board::new();
        b.load_elf(&elf).unwrap();
        b.attach_spi_device(Spi1, SpiDeviceModel::register_file(), Some((PortId::A, 4)));
        b.attach_i2c_device(I2c1, I2cDeviceModel::eeprom24(80, 256, 8, 1));
        b
    };
    let mut reference = boot();
    let mut spi = None;
    let mut start = None;
    let mut saved = None;
    let mut stopped = false;
    while reference.current_tick() < Tick(14000) {
        let now = reference.current_tick().0;
        let bus = reference.soc().bus();
        if spi.is_none()
            && let Some(due) = bus.next_event()
        {
            // MMIO occurs at the beginning of the just-retired instruction.
            assert_eq!(due, Tick(now - 1 + 8 * 2));
            spi = Some(due);
        }
        if Some(Tick(now)) == spi {
            assert_eq!(
                reference.soc_mut().cpu_read32(SPI1_BASE + 8).unwrap() & 1,
                1
            );
        }
        if !stopped {
            let isr = reference.soc_mut().cpu_read32(I2C1_BASE + 24).unwrap();
            if start.is_none()
                && reference.soc_mut().cpu_read32(I2C1_BASE + 4).unwrap() & 0x2000 != 0
            {
                start = Some(now - 1);
            }
            if let Some(t) = start {
                if now == t + 500 {
                    saved = Some(reference.save_state().unwrap());
                }
                if isr & 32 != 0 {
                    // START, address, pointer and four bytes, STOP. TXDR is preloaded.
                    let scl_ticks = 4_000_000 / 100_000;
                    assert_eq!(now, t + (1 + 6 * 9 + 1) * scl_ticks);
                    stopped = true;
                }
            }
        }
        assert!(reference.step_one(), "{}", reference.debug_summary());
    }
    assert!(stopped && spi.is_some());
    let mut restored = boot();
    restored.restore_state(&saved.unwrap()).unwrap();
    for mut b in [boot(), restored] {
        while b.current_tick() < Tick(14000) {
            b.run_until(Tick((b.current_tick().0 + 137).min(14000)));
            assert!(!b.is_halted(), "{}", b.debug_summary());
        }
        assert!(b.save_state().unwrap() == reference.save_state().unwrap());
    }
    for (i, v) in [0x00332211, 0x88776655, 0x11, 0x33221100, 0x88776655, 1]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            reference.soc_mut().cpu_read32(0x20000000 + 4 * i as u32),
            Ok(v)
        );
    }
    let SpiDeviceModel::RegisterFile { regs, .. } = &reference.spi_port(Spi1).devices()[0].model
    else {
        panic!()
    };
    assert_eq!(&regs[0][4..7], &[17, 34, 51]);
    let I2cDeviceModel::Eeprom24 { memory, .. } = &reference.i2c_port(I2c1).devices()[0] else {
        panic!()
    };
    assert_eq!(&memory[16..20], &[0x55, 0x66, 0x77, 0x88]);
}
