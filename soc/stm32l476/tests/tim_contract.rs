mod common;
use essiun_core::time::Tick;
use essiun_stm32l476::{gpio::PortId, memory_map::*};
#[test]
fn apb_div4_doubles_timer_clock() {
    for (base, bit, irq) in [
        (TIM2_BASE, 0, 28),
        (TIM3_BASE, 1, 29),
        (TIM4_BASE, 2, 30),
        (TIM5_BASE, 3, 50),
        (TIM6_BASE, 4, 54),
        (TIM7_BASE, 5, 55),
    ] {
        let mut s = common::program(&[0xe7fe]);
        for (a, v) in [
            (RCC_BASE + 8, 5 << 8),
            (RCC_BASE + 0x58, 1 << bit),
            (base + 40, 2),
            (base + 44, 4),
            (base + 20, 1),
            (base + 16, 0),
            (base + 12, 1),
            (base, 1),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(29));
        assert_eq!(s.cpu_read32(base + 36), Ok(4));
        assert_eq!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
        s.run_until(Tick(30));
        assert_ne!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
    }
}
#[test]
fn pa5_pwm_edges() {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 0x4c, 1),
        (GPIOA_BASE, 2 << 10),
        (GPIOA_BASE + 32, 1 << 20),
        (RCC_BASE + 0x58, 1),
        (TIM2_BASE + 44, 9),
        (TIM2_BASE + 52, 4),
        (TIM2_BASE + 24, 6 << 4),
        (TIM2_BASE + 32, 1),
        (TIM2_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for (t, high) in [(3, true), (4, false), (9, false), (10, true)] {
        s.run_until(Tick(t));
        assert_eq!(s.bus().gpio(PortId::A).pad_levels() & 32 != 0, high);
    }
}

#[test]
fn late_pad_mux_uses_current_counter_phase() {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 0x4c, 1),
        (RCC_BASE + 0x58, 1),
        (TIM2_BASE + 44, 9),
        (TIM2_BASE + 52, 4),
        (TIM2_BASE + 24, 6 << 4),
        (TIM2_BASE + 32, 1),
        (TIM2_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(107));
    s.cpu_write32(GPIOA_BASE, 2 << 10).unwrap();
    s.cpu_write32(GPIOA_BASE + 32, 1 << 20).unwrap();
    assert_eq!(s.bus().gpio(PortId::A).pad_levels() & 32, 0);
    assert_eq!(s.bus().next_event(), Some(Tick(110)));
}
