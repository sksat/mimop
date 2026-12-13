mod common;
use essiun_stm32l476::{gpio::PortId, memory_map::*};
#[test]
fn pc13_event_and_group_irq() {
    let mut s = common::program(&[0xbf20, 0x2001]);
    assert_eq!(s.cpu_read32(EXTI_BASE), Ok(0xff820000));
    assert_eq!(s.cpu_read32(EXTI_BASE + 32), Ok(0xffffff87));
    s.cpu_write32(RCC_BASE + 0x60, 1).unwrap();
    s.cpu_write32(SYSCFG_BASE + 20, 2 << 4).unwrap();
    s.cpu_write32(RCC_BASE + 0x4c, 4).unwrap();
    s.cpu_write32(GPIOC_BASE, 0).unwrap();
    for off in [0, 4, 8] {
        s.cpu_write32(EXTI_BASE + off, 1 << 13).unwrap();
    }
    s.step_one();
    assert!(s.is_sleeping());
    s.bus_mut().gpio_mut(PortId::C).set_external(13, Some(true));
    assert!(s.step_one());
    assert_eq!(s.cpu().r[0], 1);
    assert_ne!(s.cpu_read32(0xe000e204).unwrap() & 256, 0);
    s.cpu_write32(EXTI_BASE + 20, 1 << 13).unwrap();
    assert_eq!(s.cpu_read32(EXTI_BASE + 20), Ok(0));
}

#[test]
fn software_interrupts_clear_per_bank() {
    let mut s = common::program(&[0xe7fe]);
    for bank in [0, 32] {
        s.cpu_write32(EXTI_BASE + bank, 8).unwrap();
        s.cpu_write32(EXTI_BASE + bank + 16, 8).unwrap();
        assert_eq!(s.cpu_read32(EXTI_BASE + bank + 20), Ok(8));
    }
    assert!(s.bus().exti_irq(9));
    s.cpu_write32(EXTI_BASE + 20, 8).unwrap();
    assert!(!s.bus().exti_irq(9));
    assert_eq!(s.cpu_read32(EXTI_BASE + 16), Ok(0));
    assert_eq!(s.cpu_read32(EXTI_BASE + 52), Ok(8));
}

#[test]
fn a_pulse_between_instructions_latches_pending() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x4c, 1).unwrap();
    s.cpu_write32(GPIOA_BASE, 0).unwrap();
    s.cpu_write32(EXTI_BASE + 8, 1).unwrap();
    for high in [true, false] {
        s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(high));
    }
    assert_eq!(s.cpu_read32(EXTI_BASE + 20), Ok(1));
}

#[test]
fn held_exti_repends_until_pr_is_cleared() {
    // DDI 0403E B1.5.5. ICPR alone cannot release a held line.
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(EXTI_BASE, 1).unwrap();
    s.cpu_write32(EXTI_BASE + 16, 1).unwrap();
    for held in [true, true, false] {
        if !held {
            s.cpu_write32(EXTI_BASE + 20, 1).unwrap();
        }
        s.cpu_write32(0xe000_e280, 1 << 6).unwrap();
        assert!(s.step_one());
        assert_eq!(s.cpu_read32(0xe000_e200).unwrap() & (1 << 6) != 0, held);
    }
}

#[test]
fn masked_software_edges_can_signal_events_without_pending() {
    use essiun_core::state::SaveState;
    let mut s = common::program(&[0xbf20, 0x2001]);
    s.cpu_write32(EXTI_BASE + 4, 8).unwrap();
    for bank in [0, 32] {
        s.cpu_write32(EXTI_BASE + bank + 16, 8).unwrap();
        assert_eq!(s.cpu_read32(EXTI_BASE + bank + 16), Ok(8));
        assert_eq!(s.cpu_read32(EXTI_BASE + bank + 20), Ok(0));
    }
    s.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    for bank in [0, 32] {
        s.cpu_write32(EXTI_BASE + bank + 20, 8).unwrap();
        assert_eq!(s.cpu_read32(EXTI_BASE + bank + 16), Ok(0));
    }
}
