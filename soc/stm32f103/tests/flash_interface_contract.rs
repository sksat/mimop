use mimop_core::bus::BusAccessor;
use mimop_stm32f103::{
    bus::Stm32f103Bus,
    flash_interface::{FlashInterface, bit::*, reg::*},
    memory_map::*,
};
#[test]
fn keys_and_prefetch() {
    let mut f = FlashInterface::new();
    assert_eq!(f.read(ACR), 0x30);
    f.write(ACR, 0x20, !0);
    assert_eq!(f.read(ACR), 0);
    for reg in [KEYR, OPTKEYR] {
        f.write(reg, KEY1, !0);
        f.write(reg, KEY2, !0);
    }
    assert_eq!(f.read(CR), 1 << 9);
    for reg in [KEYR, OPTKEYR] {
        let mut f = FlashInterface::new();
        for key in [KEY2, KEY1, KEY2] {
            f.write(reg, key, !0);
        }
        assert_eq!(f.read(CR), 0x80);
    }
}

#[test]
fn option_programming_halts() {
    for bit in [4, 5] {
        let mut b = Stm32f103Bus::new(None);
        for (reg, v) in [(KEYR, KEY1), (KEYR, KEY2), (CR, 1 << bit)] {
            b.write32(&(), FLASH_INTERFACE_BASE + reg, v).unwrap();
        }
        assert!(b.take_unsupported().unwrap().contains("option programming"));
    }
}

#[test]
fn latency_at_clock_switch_and_acr_write() {
    for (mul, latency) in [(3, 0), (4, 1), (6, 1), (7, 2), (9, 2)] {
        let mut b = Stm32f103Bus::new(Some(8000000));
        b.write32(&(), FLASH_INTERFACE_BASE, latency).unwrap();
        b.write32(&(), RCC_BASE + 4, 1 << 16 | (mul - 2) << 18 | 4 << 8 | 2)
            .unwrap();
        b.write32(&(), RCC_BASE, 0x1010001).unwrap();
        assert!(b.take_unsupported().is_none());
        if latency > 0 {
            b.write32(&(), FLASH_INTERFACE_BASE, latency - 1).unwrap();
            assert!(b.take_op_limits()[0].0.contains("FLASH"));
            b.write32(&(), RCC_BASE + 4, 4 << 8).unwrap();
            b.write32(&(), RCC_BASE + 4, 4 << 8 | 2).unwrap();
            assert!(b.take_op_limits()[0].0.contains("FLASH"));
        }
    }
}
#[test]
fn halfword_and_page() {
    use mimop_core::time::Tick;
    let mut b = Stm32f103Bus::new(None);
    let f = FLASH_INTERFACE_BASE;
    for k in [KEY1, KEY2] {
        b.write32(&(), f + KEYR, k).unwrap();
    }
    b.write32(&(), f + CR, 1).unwrap();
    b.write16(&(), FLASH_BASE, 42).unwrap();
    assert_eq!(b.read32(&(), f + SR), Ok(1));
    b.set_now(Tick(1000));
    assert_eq!(b.read16(&(), 0), Ok(42));
    b.write16(&(), FLASH_BASE, 2).unwrap();
    assert_eq!(b.read32(&(), f + SR), Ok(0x24));
    b.write32(&(), f + SR, 0x24).unwrap();
    b.write16(&(), FLASH_BASE, 0).unwrap();
    b.set_now(Tick(2000));
    assert_eq!(b.read16(&(), 0), Ok(0));
    b.load_flash(1024, &[0]);
    b.write32(&(), f + CR, 2).unwrap();
    b.write32(&(), f + AR, FLASH_BASE).unwrap();
    b.write32(&(), f + CR, 66).unwrap();
    b.set_now(Tick(500000));
    assert_eq!(b.read16(&(), 0), Ok(65535));
    assert_eq!(b.read8(&(), 1024), Ok(0));
}
