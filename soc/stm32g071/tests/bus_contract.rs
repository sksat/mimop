use mimop::bus::{AccessWidth, BusAccessKind, BusAccessor, BusError};
use mimop_stm32g071::bus::Stm32g071Bus;

#[test]
fn dma2_is_unmapped_on_g071() {
    let mut b = Stm32g071Bus::new(None);
    assert!(matches!(
        b.read32(&(), 0x4002_0400),
        Err(BusError::Unmapped { .. })
    ));
}

#[test]
fn gated_dmamux_write_does_not_validate_request() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1038, 1).unwrap();
    b.write32(&(), 0x4002_0008, 1).unwrap();
    b.write32(&(), 0x4002_1038, 0).unwrap();
    b.write32(&(), 0x4002_0800, 99).unwrap();
    assert!(b.halt_reason().is_none());
}

#[test]
fn memory_bounds_and_boot_alias() {
    let mut b = Stm32g071Bus::new(None);
    b.load_flash(0, &[1, 2, 3, 4]);
    assert_eq!(b.read32(&(), 0).unwrap(), 0x0403_0201);
    assert_eq!(b.read32(&(), 0x0800_0000).unwrap(), 0x0403_0201);
    assert!(matches!(
        b.read8(&(), 0x0802_0000),
        Err(BusError::Unmapped { .. })
    ));
    b.write8(&(), 0x2000_8fff, 0xa5).unwrap();
    assert_eq!(b.read8(&(), 0x2000_8fff).unwrap(), 0xa5);
    assert!(matches!(
        b.read8(&(), 0x2000_9000),
        Err(BusError::Unmapped { .. })
    ));
}

#[test]
fn flash_alias_and_sram_lanes_at_window_edges() {
    let mut b = Stm32g071Bus::new(None);
    b.load_flash(0, &[0x12, 0x34, 0x56, 0x78]);
    b.load_flash(128 * 1024 - 4, &[0x9a, 0xbc, 0xde, 0xf0]);
    for base in [0, 0x0800_0000] {
        assert_eq!(b.read8(&(), base + 1), Ok(0x34));
        assert_eq!(b.read16(&(), base + 2), Ok(0x7856));
        assert_eq!(b.read32(&(), base + 128 * 1024 - 4), Ok(0xf0de_bc9a));
        assert!(matches!(
            b.read32(&(), base + 128 * 1024 - 2),
            Err(BusError::Alignment { .. })
        ));
        assert!(matches!(
            b.read8(&(), base + 128 * 1024),
            Err(BusError::Unmapped { .. })
        ));
    }
    let base = 0x2000_0000;
    b.write32(&(), base, 0x1234_5678).unwrap();
    b.write16(&(), base + 2, 0xabcd).unwrap();
    b.write8(&(), base + 1, 0xef).unwrap();
    assert_eq!(b.read32(&(), base), Ok(0xabcd_ef78));
    b.write32(&(), base + 36 * 1024 - 4, 0x8765_4321).unwrap();
    assert_eq!(b.read32(&(), base + 36 * 1024 - 4), Ok(0x8765_4321));
    assert!(matches!(
        b.write16(&(), base + 36 * 1024 - 1, 0),
        Err(BusError::Alignment { .. })
    ));
    assert!(matches!(
        b.write8(&(), base + 36 * 1024, 0),
        Err(BusError::Unmapped { .. })
    ));
    assert_eq!(
        b.probe(
            &(),
            base + 36 * 1024 - 2,
            AccessWidth::Word,
            BusAccessKind::Read
        ),
        Err(BusError::Alignment {
            address: base + 36 * 1024 - 2,
            width: AccessWidth::Word
        })
    );
}

#[test]
fn gpio_lanes_brr_and_gate() {
    let mut b = Stm32g071Bus::new(None);
    assert_eq!(b.read32(&(), 0x5000_0000).unwrap(), 0);
    b.write32(&(), 0x4002_1034, 1).unwrap();
    assert_eq!(b.read32(&(), 0x5000_0000).unwrap(), 0xebff_ffff);
    b.write8(&(), 0x5000_0014, 0xff).unwrap();
    b.write16(&(), 0x5000_0028, 0x000f).unwrap();
    assert_eq!(b.read32(&(), 0x5000_0014).unwrap(), 0x00f0);
}

#[test]
fn flash_write_sets_pgserr_and_unlock_requires_both_keys() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x0800_0000, 0).unwrap();
    assert_eq!(b.read32(&(), 0x0800_0000).unwrap(), 0xffff_ffff);
    assert_ne!(b.read32(&(), 0x4002_2010).unwrap() & (1 << 7), 0);
    b.write32(&(), 0x4002_2008, 0x4567_0123).unwrap();
    assert_ne!(b.read32(&(), 0x4002_2014).unwrap() & (1 << 31), 0);
    b.write32(&(), 0x4002_2008, 0xcdef_89ab).unwrap();
    assert_eq!(b.read32(&(), 0x4002_2014).unwrap() & (1 << 31), 0);
    b.write32(&(), 0x4002_2014, 1).unwrap();
    assert!(b.halt_reason().is_none());
}

#[test]
fn holes_and_known_unimplemented_blocks_are_distinct() {
    let mut b = Stm32g071Bus::new(None);
    assert!(matches!(
        b.read32(&(), 0x6000_0000),
        Err(BusError::Unmapped { .. })
    ));
    assert_eq!(b.read32(&(), 0x4002_1800).unwrap(), 0);
    assert_eq!(b.halt_reason(), None);
}

#[test]
fn peripheral_reset_clears_registers_and_blocks_writes_while_asserted() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_1034, 1).unwrap();
    b.write32(&(), 0x5000_0014, 0xff).unwrap();
    b.write32(&(), 0x4002_1024, 1).unwrap();
    assert_eq!(b.read32(&(), 0x5000_0014).unwrap(), 0);
    b.write32(&(), 0x5000_0014, 0xaa).unwrap();
    b.write32(&(), 0x4002_1024, 0).unwrap();
    assert_eq!(b.read32(&(), 0x5000_0014).unwrap(), 0);
}

#[test]
fn pwr_and_syscfg_reset_restore_power_on_state() {
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_103c, 1 << 28).unwrap();
    b.write32(&(), 0x4002_1040, 1).unwrap();
    b.write32(&(), 0x4000_7000, 2 << 9).unwrap();
    b.write32(&(), 0x4001_0000, 1 << 8).unwrap();
    b.write32(&(), 0x4002_102c, 1 << 28).unwrap();
    b.write32(&(), 0x4002_1030, 1).unwrap();
    b.write32(&(), 0x4002_102c, 0).unwrap();
    b.write32(&(), 0x4002_1030, 0).unwrap();
    assert_eq!(b.read32(&(), 0x4000_7000).unwrap(), 0x200);
    assert_eq!(b.read32(&(), 0x4001_0000).unwrap(), 0);
}

#[test]
fn peek_does_not_consume_usart_rx_data() {
    use mimop::time::Tick;
    let mut b = Stm32g071Bus::new(None);
    b.write32(&(), 0x4002_103c, 1 << 17).unwrap();
    b.write32(&(), 0x4000_440c, 16).unwrap();
    b.write32(&(), 0x4000_4400, 1 | 1 << 2).unwrap();
    b.usart[1].inject_rx(0x41, Tick(0));
    assert_eq!(b.peek(0x4000_4424, 4), Some(0x41));
    assert_eq!(b.read32(&(), 0x4000_4424).unwrap(), 0x41);
    assert_eq!(b.read32(&(), 0x4000_4424).unwrap(), 0);
}

#[test]
fn rts_pad_is_released_when_its_alternate_function_changes() {
    use mimop_stm32g071::gpio::PinDrive;
    let mut b = Stm32g071Bus::new(None);
    let mut write = |a: u32, v: u32| {
        b.write32(&(), a, v).unwrap();
        b.gpio[0].drive()[12]
    };
    write(0x4002_1034, 1); // IOPENR: GPIOA
    write(0x4002_1040, 1 << 14); // APBENR2: USART1
    write(0x4001_3808, 1 << 8); // CR3: RTSE
    write(0x4001_3800, 0xd); // CR1: UE, RE, TE
    write(0x5000_0024, 1 << 16); // PA12 AF1: USART1_RTS_DE
    let rts = write(0x5000_0000, !(1 << 24)); // PA12: alternate function
    assert_eq!(rts, PinDrive::Low);
    let released = write(0x5000_0024, 6 << 16); // PA12 AF6: I2C2_SDA
    assert_eq!(released, PinDrive::Undriven);
}
