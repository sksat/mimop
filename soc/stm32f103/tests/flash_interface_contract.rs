use essiun_core::bus::BusAccessor;
use essiun_stm32f103::{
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
fn programming_halts() {
    for bit in [0, 1, 2, 4, 5, 6] {
        let mut b = Stm32f103Bus::new(None);
        for (reg, v) in [(KEYR, KEY1), (KEYR, KEY2), (CR, 1 << bit)] {
            b.write32(&(), FLASH_INTERFACE_BASE + reg, v).unwrap();
        }
        assert!(
            b.take_unsupported()
                .unwrap()
                .contains("flash programming not modelled")
        );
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
            assert!(b.take_unsupported().unwrap().contains("FLASH"));
            b.write32(&(), RCC_BASE + 4, 4 << 8).unwrap();
            b.write32(&(), RCC_BASE + 4, 4 << 8 | 2).unwrap();
            assert!(b.take_unsupported().unwrap().contains("FLASH"));
        }
    }
}
