use essiun_core::bus::{BusAccessor, BusError};
use essiun_stm32f103::{bus::Stm32f103Bus, memory_map::*};
#[test]
fn c8_extents_and_boot_alias() {
    let mut b = Stm32f103Bus::new(None);
    b.load_flash(65532, &[1, 2, 3, 4]);
    for base in [0, FLASH_BASE] {
        b.write16(&(), base + 65532, 0).unwrap();
        assert_eq!(b.read32(&(), base + 65532).unwrap(), 0x04030201);
        assert_eq!(b.read32(&(), FLASH_INTERFACE_BASE + 12).unwrap(), 4);
        b.write8(&(), FLASH_INTERFACE_BASE + 12, 4).unwrap();
        assert_eq!(b.read32(&(), FLASH_INTERFACE_BASE + 12).unwrap(), 0);
    }
    b.write8(&(), SRAM_BASE + 20479, 42).unwrap();
    assert_eq!(b.peek(SRAM_BASE + 20479, 1), Some(42));
    for address in [65536, FLASH_BASE + 65536, SRAM_BASE + 20480] {
        assert_eq!(b.read8(&(), address), Err(BusError::Unmapped { address }));
        assert_eq!(
            b.write32(&(), address, 0),
            Err(BusError::Unmapped { address })
        );
        assert_eq!(b.peek(address - 1, 2), None);
    }
    assert_eq!(b.read32(&(), DBGMCU_BASE).unwrap(), 0x20036410);
    b.write8(&(), DBGMCU_BASE + 5, 0xff).unwrap();
    assert_eq!(b.read32(&(), DBGMCU_BASE + 4).unwrap(), 0xff00);
}

#[test]
fn restore_preserves_swj_wire_deadlines_and_exti_baseline() {
    use essiun_core::{
        state::{RestoreState, StateMeta, decode_state, encode_state},
        time::Tick,
    };
    use essiun_stm32f103::gpio::{PinDrive, PortId::A};
    let mut b = Stm32f103Bus::new(None);
    for (address, value) in [
        (RCC_BASE + 24, 0x4005),
        (AFIO_BASE + 4, 4 << 24),
        (USART1_BASE + 8, 16),
        (USART1_BASE + 12, 0x2004),
    ] {
        b.write32(&(), address, value).unwrap();
    }
    b.gpio_mut(A).set_external(0, Some(true));
    b.write32(&(), EXTI_BASE + 8, 1).unwrap();
    assert!(b.push_rx_on_pin(A, 10, 0x55, Tick(40)));
    b.set_now(Tick(80));
    let meta = StateMeta {
        id: "f103-bus",
        schema_version: 1,
        variant: &[],
        firmware_fingerprint: None,
    };
    let bytes = encode_state(meta, &b).unwrap();
    let (_, mut restored) = decode_state::<Stm32f103Bus>(&bytes, "f103-bus", 1).unwrap();
    restored.validate_restored().unwrap();
    restored.rebuild_caches();
    assert_eq!(restored.gpio(A).drive()[13], PinDrive::Undriven);
    assert_eq!(restored.next_event(), Some(Tick(200)));
    restored.sync(Tick(200));
    assert_eq!(restored.read32(&(), USART1_BASE + 4).unwrap(), 0x55);
    assert_eq!(restored.exti().read(20), 0);
}
