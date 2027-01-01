mod common;
use mimop::time::Tick;
use mimop_stm32l476::{gpio::PortId, memory_map::*};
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

#[test]
fn apb2_pwm_requires_moe_and_uses_ppre2() {
    for (base, bit, pin, af, ppre, scale) in [
        (TIM1_BASE, 11, 8, 1, 0, 1),
        (TIM1_BASE, 11, 8, 1, 4, 1),
        (TIM1_BASE, 11, 8, 1, 5, 2),
        (TIM15_BASE, 16, 2, 14, 0, 1),
    ] {
        let mut s = common::program(&[0xe7fe]);
        for (a, v) in [
            (RCC_BASE + 8, (7 << 8) | (ppre << 11)),
            (RCC_BASE + 0x4c, 1),
            (GPIOA_BASE, 2 << (pin * 2)),
            (GPIOA_BASE + 32 + 4 * (pin / 8), af << (4 * (pin % 8))),
            (RCC_BASE + 0x60, 1 << bit),
            (base + 44, 9),
            (base + 52, 4),
            (base + 24, 6 << 4),
            (base + 32, 1),
            (base, 1),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        assert_eq!(s.bus().gpio(PortId::A).pad_levels() & (1 << pin), 0);
        s.cpu_write32(base + 68, 1 << 15).unwrap();
        for (t, high) in [(3, true), (4, false), (9, false), (10, true)] {
            s.run_until(Tick(t * scale));
            assert_eq!(s.bus().gpio(PortId::A).pad_levels() & (1 << pin) != 0, high);
        }
        s.cpu_write32(RCC_BASE + 0x40, 1 << bit).unwrap();
        s.cpu_write32(RCC_BASE + 0x40, 0).unwrap();
        assert_eq!(s.cpu_read32(base + 68), Ok(0));
    }
}

#[test]
fn tim8_pc6_capture_clears_cc_irq_on_read() {
    let mut s = common::program(&[0xe7fe]);
    for (a, v) in [
        (RCC_BASE + 0x4c, 4),
        (GPIOC_BASE, 2 << 12),
        (GPIOC_BASE + 32, 3 << 24),
        (RCC_BASE + 0x60, 1 << 13),
        (TIM8_BASE + 44, 99),
        (TIM8_BASE + 24, 1),
        (TIM8_BASE + 32, 1),
        (TIM8_BASE + 12, 2),
        (TIM8_BASE, 1),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(42));
    s.bus_mut().set_external(PortId::C, 6, Some(true));
    s.run_until(Tick(43));
    assert_ne!(s.snapshot().scs.nvic_line[1] & (1 << 14), 0);
    assert_eq!(s.cpu_read32(TIM8_BASE + 52), Ok(42));
    s.run_until(Tick(44));
    assert_eq!(s.snapshot().scs.nvic_line[1] & (1 << 14), 0);
}

#[test]
fn shared_irq_stays_high_until_both_sources_clear() {
    for (other, bit, irq, flag) in [
        (TIM15_BASE, 16, 24, 128),
        (TIM16_BASE, 17, 25, 1),
        (TIM17_BASE, 18, 26, 32),
    ] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + 0x60, (1 << 11) | (1 << bit))
            .unwrap();
        s.cpu_write32(TIM1_BASE + 12, flag).unwrap();
        s.cpu_write32(other + 12, 1).unwrap();
        for (addr, value, high) in [
            (other + 20, 1, true),
            (TIM1_BASE + 20, flag, true),
            (other + 16, 0, true),
            (TIM1_BASE + 16, 0, false),
        ] {
            s.cpu_write32(addr, value).unwrap();
            assert!(s.step_one());
            assert_eq!(s.snapshot().scs.nvic_line[0] & (1 << irq) != 0, high);
        }
    }
}

#[test]
fn tim16_update_and_tim1_compare_count_handlers() {
    for (base, bit, irq, ie) in [(TIM16_BASE, 17, 25, 1), (TIM1_BASE, 11, 27, 2)] {
        let mut s = common::timer_irq(base, bit, irq, ie);
        s.run_until(Tick(330));
        assert_eq!(s.cpu().r[7], 3);
    }
}

#[test]
fn advanced_events_assert_only_their_own_vector() {
    for (base, bit, first) in [(TIM1_BASE, 11, 24), (TIM8_BASE, 13, 43)] {
        let mut s = common::program(&[0xe7fe]);
        s.cpu_write32(RCC_BASE + 0x60, 1 << bit).unwrap();
        s.cpu_write32(base + 12, 0xff).unwrap();
        for (event, vector) in [(128, 0), (1, 1), (32, 2), (64, 2), (16, 3)] {
            s.cpu_write32(base + 16, 0).unwrap();
            s.cpu_write32(base + 20, event).unwrap();
            assert!(s.step_one());
            let word = s.snapshot().scs.nvic_line[first / 32];
            assert_eq!((word >> (first % 32)) & 15, 1 << vector);
        }
    }
}

#[test]
fn repetition_counter_controls_update_deadline() {
    for (base, bit, due) in [
        (TIM1_BASE, 11, 514),
        (TIM8_BASE, 13, 514),
        (TIM15_BASE, 16, 2),
        (TIM16_BASE, 17, 2),
        (TIM17_BASE, 18, 2),
    ] {
        let mut s = common::program(&[0xe7fe]);
        for (a, v) in [
            (RCC_BASE + 0x60, 1 << bit),
            (base + 44, 1),
            (base + 48, 256),
            (base + 20, 1),
            (base + 16, 0),
            (base + 12, 1),
            (base, 1),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        assert_eq!(s.bus().next_event(), Some(Tick(due)));
        s.run_until(Tick(due - 1));
        assert_eq!(s.cpu_read32(base + 16).unwrap() & 1, 0);
        s.run_until(Tick(due));
        assert_eq!(s.cpu_read32(base + 16).unwrap() & 1, 1);
    }
}

#[test]
fn pa0_af_switch_replaces_cached_pwm_deadline() {
    let mut s = common::program(&[0xe7fe]);
    s.cpu_write32(RCC_BASE + 0x4c, 1).unwrap();
    s.cpu_write32(GPIOA_BASE, 2).unwrap();
    s.cpu_write32(GPIOA_BASE + 32, 1).unwrap();
    s.cpu_write32(RCC_BASE + 0x58, 9).unwrap();
    for (base, compare) in [(TIM2_BASE, 7), (TIM5_BASE, 3)] {
        for (off, value) in [(44, 9), (52, compare), (24, 6 << 4), (32, 1), (0, 1)] {
            s.cpu_write32(base + off, value).unwrap();
        }
    }
    s.run_until(Tick(4));
    assert_eq!(s.bus().next_event(), Some(Tick(7)));
    assert_eq!(s.bus().gpio(PortId::A).pad_levels() & 1, 1);
    s.cpu_write32(GPIOA_BASE + 32, 2).unwrap();
    assert_eq!(s.bus().gpio(PortId::A).pad_levels() & 1, 0);
    assert_eq!(s.bus().next_event(), Some(Tick(10)));
    let mut restored = s.fork().unwrap();
    for x in [&mut s, &mut restored] {
        x.run_until(Tick(9));
        assert_eq!(x.bus().gpio(PortId::A).pad_levels() & 1, 0);
        x.run_until(Tick(10));
        assert_eq!(x.bus().gpio(PortId::A).pad_levels() & 1, 1);
    }
}

// RM0351 §§9.2.8, 30.3.16, 32.5.13. A second UDF inside HardFault asserts LOCKUP.
#[test]
fn core_lockup_drives_system_break() {
    for connected in [false, true] {
        let mut s = common::program(&[0xde00]);
        s.bus_mut().load_flash(0x200, &0xde00u16.to_le_bytes());
        s.cpu_write32(RCC_BASE + 0x60, 0x72801).unwrap();
        s.cpu_write32(SYSCFG_BASE + 0x1c, if connected { 9 } else { 0 })
            .unwrap();
        s.cpu_write32(SYSCFG_BASE + 0x1c, 0).unwrap();
        let timers = [TIM1_BASE, TIM8_BASE, TIM15_BASE, TIM16_BASE, TIM17_BASE];
        for base in timers {
            s.cpu_write32(base + 0x44, 0x8000).unwrap();
            s.cpu_write32(base + 12, 128).unwrap();
        }
        s.run_until(Tick(20));
        assert!(
            s.halt_reason().is_some_and(|r| r.starts_with("lockup:")),
            "{:?}",
            s.halt_reason()
        );
        for base in timers {
            let flag = if matches!(base, TIM1_BASE | TIM8_BASE) {
                8192
            } else {
                128
            };
            assert_eq!(s.cpu_read32(base + 0x44).unwrap() & 0x8000 != 0, !connected);
            assert_eq!(
                s.cpu_read32(base + 16).unwrap() & 0x2180,
                if connected { flag } else { 0 }
            );
        }
        // Clearing an ECC flag must not release the lockup break.
        assert!(s.inject_flash_ecc(0x0800_0008, true));
        s.cpu_write32(0x4002_2018, 1 << 31).unwrap();
        for base in timers {
            s.cpu_write32(base + 16, 0).unwrap();
            s.cpu_write32(base + 0x44, 0x8000).unwrap();
            assert_eq!(s.cpu_read32(base + 0x44).unwrap() & 0x8000 != 0, !connected);
        }
    }
}

// RM0351 §9.2.8. PVD protection persists across a write of zero to the lock.
#[test]
fn pvd_break_lock() {
    let mut s = common::program(&[0xbf00]);
    let cfg = SYSCFG_BASE + 0x1c;
    let pwr = PWR_BASE + 4;
    for (a, v) in [
        (RCC_BASE + 0x60, 1),
        (RCC_BASE + 0x58, 1 << 28),
        (pwr, 15),
        (cfg, 4),
        (cfg, 0),
        (pwr, 0),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert_eq!(s.cpu_read32(cfg), Ok(4));
    assert_eq!(s.cpu_read32(pwr), Ok(15));
}
