use essiun_core::bus::BusAccessor;
use essiun_stm32f103::{bus::Stm32f103Bus, gpio::PortId::*, memory_map::*};
#[test]
fn mux_rebases_and_edges_latch() {
    let mut b = Stm32f103Bus::new(None);
    b.write32(&(), RCC_BASE + 24, 1).unwrap();
    for o in [0, 4, 8, 12] {
        b.write32(&(), EXTI_BASE + o, 2).unwrap();
    }
    b.gpio_mut(B).set_external(1, Some(true));
    b.write32(&(), AFIO_BASE + 8, 16).unwrap();
    assert!(!b.exti_irq(7));
    assert!(!b.take_exti_event());
    for level in [false, true] {
        b.gpio_mut(B).set_external(1, Some(level));
        assert!(b.exti_irq(7));
        assert!(b.take_exti_event());
        b.write8(&(), EXTI_BASE + 20, 2).unwrap();
        assert!(!b.exti_irq(7));
    }
}

#[test]
fn swier_irq_groups() {
    let mut b = Stm32f103Bus::new(None);
    b.write32(&(), EXTI_BASE, !0).unwrap();
    for (line, irq) in [
        6, 7, 8, 9, 10, 23, 23, 23, 23, 23, 40, 40, 40, 40, 40, 40, 1, 41, 42,
    ]
    .into_iter()
    .enumerate()
    {
        b.write32(&(), EXTI_BASE + 16, 1 << line).unwrap();
        for n in 0..43 {
            assert_eq!(b.exti_irq(n), n == irq);
        }
        b.write32(&(), EXTI_BASE + 20, 1 << line).unwrap();
        assert_eq!(b.exti().read(16), 0);
    }
}
