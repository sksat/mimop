mod common;

use essiun_stm32f103::{gpio::PortId, memory_map as m};

#[test]
fn medium_density_vectors() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(0xe000_e004), Ok(1));
    for (addr, mask) in [
        (0xe000_e100, !0),
        (0xe000_e104, 0x7ff),
        (0xe000_e108, 0),
        (0xe000_e428, 0x00f0_f0f0),
    ] {
        s.cpu_write32(addr, !0).unwrap();
        assert_eq!(s.cpu_read32(addr), Ok(mask));
    }
    assert_eq!(s.snapshot().scs.nvic_priority.len(), 43);
}

#[test]
fn exti0_and_usart1_enter_and_return() {
    for irq in [6, 37] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(0xe000_e100 + 4 * (irq / 32), 1 << (irq % 32))
            .unwrap();
        if irq == 6 {
            s.cpu_write32(m::EXTI_BASE, 1).unwrap();
            s.cpu_write32(m::EXTI_BASE + 16, 1).unwrap();
        } else {
            s.cpu_write32(m::RCC_BASE + 0x18, 0x4004).unwrap();
            s.cpu_write32(m::USART1_BASE + 8, 16).unwrap();
            s.cpu_write32(m::USART1_BASE + 12, 0x2024).unwrap();
            assert!(s.inject_rx_on_pin(PortId::A, 10, 42));
        }
        assert!(s.step_one());
        assert_eq!(u32::from(s.cpu().exception_number), 16 + irq);
        if irq == 6 {
            s.cpu_write32(m::EXTI_BASE + 20, 1).unwrap();
        } else {
            assert_eq!(s.cpu_read32(m::USART1_BASE + 4), Ok(42));
        }
        assert!(s.step_one());
        assert_eq!(s.cpu().exception_number, 0);
    }
}

#[test]
fn rcc_ready_and_flash_error_lines() {
    use essiun_stm32f103::{flash_interface as flash, rcc};
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(0xe000_e100, 1 << 5).unwrap();
    s.cpu_write32(m::RCC_BASE + rcc::reg::CIR, 1 << 8).unwrap();
    s.cpu_write32(m::RCC_BASE + rcc::reg::CSR, 1).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 21);
    s.cpu_write32(m::RCC_BASE + rcc::reg::CIR, 1 << 16).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 0);

    // Flash array writes set PGERR even though programming is unsupported.
    for key in [flash::bit::KEY1, flash::bit::KEY2] {
        s.cpu_write32(m::FLASH_INTERFACE_BASE + flash::reg::KEYR, key)
            .unwrap();
    }
    s.cpu_write32(m::FLASH_INTERFACE_BASE + flash::reg::CR, 1 << 10)
        .unwrap();
    s.cpu_write32(0xe000_e100, 1 << 4).unwrap();
    s.cpu_mut().r[1] = m::FLASH_BASE;
    s.bus_mut().load_flash(0x100, &0x6008u16.to_le_bytes());
    s.run_until(essiun_core::time::Tick(4));
    assert_eq!(s.cpu().exception_number, 20);
}
