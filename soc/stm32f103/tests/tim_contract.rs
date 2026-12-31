mod common;
use mimop::{bus::BusAccessor, time::Tick};
use mimop_stm32f103::{bus::Stm32f103Bus, gpio::PortId::*, memory_map::*};

#[test]
fn apb_gate_reset_and_vectors() {
    for (base, en, bit, irq) in [
        (0x40012c00, 24, 1 << 11, 25),
        (0x40000000, 28, 1, 28),
        (0x40000400, 28, 2, 29),
        (0x40000800, 28, 4, 30),
    ] {
        let mut s = common::program(&[0xe7fe]);
        for (a, v) in [(base + 44, 12), (RCC_BASE + en, bit)] {
            s.cpu_write32(a, v).unwrap();
        }
        assert_eq!(s.cpu_read32(base + 44).unwrap(), 0xffff);
        for (a, v) in [(base + 44, 0x10003), (base + 12, 1), (base, 1)] {
            s.cpu_write32(a, v).unwrap();
        }
        assert_eq!(s.cpu_read32(base + 44).unwrap(), 3);
        assert_eq!(s.bus().next_event(), Some(Tick(4)));
        s.run_until(Tick(4));
        assert_eq!(s.cpu_read32(0xe000e200).unwrap(), 1 << irq);
        s.cpu_write32(RCC_BASE + en - 12, bit).unwrap();
        s.cpu_write32(RCC_BASE + en - 12, 0).unwrap();
        assert_eq!(s.cpu_read32(base + 44).unwrap(), 0xffff);
    }
}

#[test]
fn remapped_pwm_edges_at_twice_pclk1() {
    for (t, gate, map, port, pin) in [
        (0x40000000, 1, 0, A, 0),
        (0x40000000, 1, 1 << 8, A, 15),
        (0x40000400, 2, 0, A, 6),
        (0x40000400, 2, 2 << 10, B, 4),
    ] {
        let mut b = Stm32f103Bus::new(None);
        for (a, v) in [
            (RCC_BASE + 24, 13),
            (RCC_BASE + 28, gate),
            (RCC_BASE + 4, 4 << 8),
            (AFIO_BASE + 4, map | 2 << 24),
            (port.base() + 4 * (pin / 8), 0xa << ((pin % 8) * 4)),
            (t + 44, 9),
            (t + 52, 4),
            (t + 24, 0x60),
            (t + 32, 1),
            (t, 1),
        ] {
            b.write32(&(), a, v).unwrap();
        }
        b.set_pad_edge_recording(true);
        b.set_now(Tick(21));
        assert_eq!(
            b.take_pad_edges()
                .iter()
                .map(|e| (e.port, e.pin, e.tick.0, e.level))
                .collect::<Vec<_>>(),
            [4, 10, 14, 20].map(|x| (port, pin as u8, x, x % 10 == 0))
        );
    }
}
#[test]
fn capture_and_unsupported_dma() {
    let mut b = Stm32f103Bus::new(None);
    let t = 0x40000000;
    for (a, v) in [
        (RCC_BASE + 28, 1),
        (t + 44, 99),
        (t + 24, 1),
        (t + 32, 1),
        (t, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.set_now(Tick(17));
    b.gpio_mut(A).set_external(0, Some(true));
    assert_eq!(b.read32(&(), t + 52).unwrap(), 17);
    b.write32(&(), t + 12, 1 << 14).unwrap();
    assert!(b.take_unsupported().unwrap().starts_with("unsupported:"));
}

#[test]
fn advanced_irq_split_repetition_and_main_output() {
    for (event, irq) in [(128, 24), (1, 25), (64, 26), (32, 26), (2, 27)] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + 24, 1 << 11).unwrap();
        s.cpu_write32(TIM1_BASE + 12, event).unwrap();
        s.cpu_write32(TIM1_BASE + 20, event).unwrap();
        assert!(s.step_one());
        assert_eq!(s.snapshot().scs.nvic_line[0], 1 << irq);
    }
    let mut b = Stm32f103Bus::new(None);
    let t = TIM1_BASE;
    for (a, v) in [
        (RCC_BASE + 24, 0x804),
        (GPIOA_BASE + 4, 0x4444444a),
        (t + 44, 9),
        (t + 48, 1),
        (t + 20, 1),
        (t + 16, 0),
        (t + 12, 1),
        (t + 24, 0x50),
        (t + 32, 1),
        (t, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert_eq!(b.gpio(A).pad_levels() & 256, 0);
    b.write32(&(), t + 68, 1 << 15).unwrap();
    assert_ne!(b.gpio(A).pad_levels() & 256, 0);
    assert_eq!(b.next_event(), Some(Tick(20)));
    b.set_now(Tick(10));
    assert_eq!(b.read32(&(), t + 16).unwrap() & 1, 0);
    b.set_now(Tick(20));
    assert_eq!(b.read32(&(), t + 16).unwrap() & 1, 1);
}

#[test]
fn compare_sleep_deadline_freezes_with_clock_gate() {
    let mut s = common::program(&[0xbf30, 0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 28, 1),
        (RCC_BASE + 4, 5 << 8),
        (TIM2_BASE + 44, 100),
        (TIM2_BASE + 52, 10),
        (TIM2_BASE + 12, 2),
        (TIM2_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(8));
    s.cpu_write32(RCC_BASE + 28, 0).unwrap();
    assert_eq!(s.bus().next_event(), None);
    s.run_until(Tick(30));
    s.cpu_write32(RCC_BASE + 28, 1).unwrap();
    assert_eq!(s.bus().next_event(), Some(Tick(42)));
    s.run_until(Tick(42));
    assert_eq!(s.snapshot().scs.nvic_line[0], 1 << 28);
}

#[test]
fn automatic_main_output_checks_pa9_contention_at_update() {
    let mut b = Stm32f103Bus::new(None);
    for (a, v) in [
        (RCC_BASE + 24, 0x4804),
        (GPIOA_BASE + 4, 0x444444a4),
        (USART1_BASE + 12, 0x2008),
        (TIM1_BASE + 44, 9),
        (TIM1_BASE + 24, 0x5000),
        (TIM1_BASE + 32, 16),
        (TIM1_BASE + 68, 1 << 14),
        (TIM1_BASE, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.set_now(Tick(9));
    assert_eq!(b.take_unsupported(), None);
    b.set_now(Tick(10));
    let reason = b.take_unsupported().unwrap();
    assert!(
        reason.starts_with("unsupported:") && reason.contains("USART1") && reason.contains("TIM")
    );
}

#[test]
fn shared_ti1_capture_tracks_pull_changes_across_restore() {
    // RM0008 §15.3.6: direct IC1 and indirect IC2 share one TI1 edge detector input.
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 24, 12),
        (RCC_BASE + 28, 1),
        (GPIOA_BASE, 0x4444_4448),
        (GPIOA_BASE + 16, 1),
        (TIM2_BASE + 44, 99),
        (TIM2_BASE + 24, 0x201),
        (TIM2_BASE + 32, 0x31),
        (TIM2_BASE + 12, 6),
        (TIM2_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(7));
    let mut s = s.fork().unwrap();
    s.cpu_write32(GPIOB_BASE + 16, 1).unwrap();
    assert_eq!(s.cpu_read32(TIM2_BASE + 16).unwrap() & 6, 0);
    s.cpu_write32(GPIOA_BASE + 20, 1).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.nvic_line[0], 1 << 28);
    assert_eq!(s.cpu_read32(TIM2_BASE + 56).unwrap(), 7);
    s.cpu_write32(GPIOA_BASE + 16, 1).unwrap();
    assert_eq!(s.cpu_read32(TIM2_BASE + 52).unwrap(), 8);
}

#[test]
fn pwm_drives_exti_between_timer_status_reads() {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 24, 4),
        (RCC_BASE + 28, 1),
        (GPIOA_BASE, 0x4444_444a),
        (TIM2_BASE + 44, 9),
        (TIM2_BASE + 52, 4),
        (TIM2_BASE + 24, 0x60),
        (TIM2_BASE + 32, 1),
        (EXTI_BASE, 1),
        (EXTI_BASE + 12, 1),
        (TIM2_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    for tick in [4, 14, 24] {
        s.run_until(Tick(tick));
        assert_eq!(s.snapshot().scs.nvic_line[0], 1 << 6);
        // DDI 0403E B1.5.5: ICPR cannot permanently clear a held level.
        s.cpu_write32(0xe000_e280, 1 << 6).unwrap();
        assert!(s.step_one());
        assert_eq!(s.cpu_read32(0xe000_e200).unwrap(), 1 << 6);
        s.cpu_write32(EXTI_BASE + 20, 1).unwrap();
        assert!(s.step_one());
        assert_eq!(s.snapshot().scs.nvic_line[0], 0);
        s.cpu_read32(TIM2_BASE + 16).unwrap();
    }
}

#[test]
fn remapping_ti1_primes_the_new_pin_and_releases_the_old_one() {
    // RM0008 §9.3.8: partial TIM2 remap moves TI1 to PA15 after JTAG release.
    let mut b = Stm32f103Bus::new(None);
    b.gpio_mut(A).set_external(15, Some(true));
    for (a, v) in [
        (RCC_BASE + 24, 5),
        (RCC_BASE + 28, 1),
        (TIM2_BASE + 44, 99),
        (TIM2_BASE + 24, 1),
        (TIM2_BASE + 32, 3),
        (TIM2_BASE, 1),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    b.set_now(Tick(5));
    b.write32(&(), AFIO_BASE + 4, (2 << 24) | (1 << 8)).unwrap();
    b.gpio_mut(A).set_external(0, Some(true));
    b.gpio_mut(A).set_external(0, Some(false));
    assert_eq!(b.read32(&(), TIM2_BASE + 16).unwrap() & 2, 0);
    b.set_now(Tick(9));
    b.gpio_mut(A).set_external(15, Some(false));
    assert_eq!(b.read32(&(), TIM2_BASE + 52).unwrap(), 9);
}
