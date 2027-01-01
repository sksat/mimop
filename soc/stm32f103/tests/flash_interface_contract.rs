use mimop::bus::BusAccessor;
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
    use mimop::time::Tick;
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

// PM0075 §§2.3–2.4, option halfwords and medium-density WRP groups.
#[test]
fn options_are_complemented_and_loaded_on_reset() {
    use mimop::time::Tick;
    use mimop_stm32f103::system::Stm32f103System;
    let mut s = Stm32f103System::new(None);
    s.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    s.reset().unwrap();
    let f = FLASH_INTERFACE_BASE;
    for r in [KEYR, OPTKEYR] {
        for k in [KEY1, KEY2] {
            s.cpu_write32(f + r, k).unwrap();
        }
    }
    s.cpu_write32(f + CR, 0x260).unwrap();
    s.run_until(Tick(200000));
    s.cpu_write32(f + CR, 0x210).unwrap();
    s.bus_mut().write16(&(), 0x1ffff800, 0xa5).unwrap();
    s.run_until(Tick(201000));
    s.bus_mut().write16(&(), 0x1ffff808, 0xfe).unwrap();
    s.run_until(Tick(202000));
    assert_eq!(s.bus_mut().read16(&(), 0x1ffff808), Ok(0x01fe));
    assert_eq!(s.cpu_read32(f + WRPR), Ok(!0));
    s.reset().unwrap();
    assert_eq!(s.cpu_read32(f + WRPR), Ok(!1));
    for k in [KEY1, KEY2] {
        s.cpu_write32(f + KEYR, k).unwrap();
    }
    s.cpu_write32(f + CR, 1).unwrap();
    s.bus_mut().write16(&(), FLASH_BASE + 4094, 0).unwrap();
    assert_eq!(s.cpu_read32(f + SR), Ok(16));
}

// PM0075 §2.4.1. Only the transition back to the unprotected RDP key erases main flash.
#[test]
fn regression_erases_once() {
    use mimop::time::Tick;
    use mimop_stm32f103::system::Stm32f103System;
    let mut s = Stm32f103System::new(None);
    s.bus_mut()
        .load_flash(0, &[0, 16, 0, 32, 9, 0, 0, 8, 254, 231]);
    s.reset().unwrap();
    let f = FLASH_INTERFACE_BASE;
    for round in 0..2 {
        for r in [KEYR, OPTKEYR] {
            for k in [KEY1, KEY2] {
                s.cpu_write32(f + r, k).unwrap();
            }
        }
        if round == 0 {
            s.cpu_write32(f + CR, 0x260).unwrap();
            s.run_until(Tick(200000));
            s.reset().unwrap();
            assert_ne!(s.cpu_read32(f + OBR).unwrap() & 2, 0);
        }
    }
    s.cpu_write32(f + CR, 0x210).unwrap();
    s.bus_mut().write16(&(), 0x1ffff800, 0xa5).unwrap();
    s.bus_mut().set_now(Tick(400000));
    assert_eq!(s.bus_mut().read32(&(), FLASH_BASE), Ok(!0));
    s.bus_mut().load_flash(4096, &[17]);
    s.bus_mut().write16(&(), 0x1ffff804, 0x55).unwrap();
    s.bus_mut().set_now(Tick(401000));
    assert_eq!(s.bus_mut().read8(&(), FLASH_BASE + 4096), Ok(17));
}
