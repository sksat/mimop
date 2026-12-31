mod common;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32l476::memory_map::*;
#[test]
fn pll_switch_and_systick() {
    // r0=RCC, r1=PLLCFGR, r2=CR, r3=SW, r4=FLASH_ACR, r5=LATENCY+cache, r6=PWR, r7=VOS.
    let mut s = common::program(&[
        0x6037, 0x6025, 0x60c1, 0x6002, 0x6801, 0x0189, 0xd5fc, 0x6083, 0xe7fe,
    ]);
    s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
    s.cpu_write32(PWR_BASE, 0x400).unwrap();
    for (i, v) in [
        RCC_BASE,
        0x01002801,
        0x01000063,
        3,
        FLASH_INTERFACE_BASE,
        0x604,
        PWR_BASE,
        0x200,
    ]
    .into_iter()
    .enumerate()
    {
        s.cpu_mut().r[i] = v;
    }
    s.bus_mut().load_flash(0x200, &[1, 0x37, 0x70, 0x47]);
    s.cpu_write32(0xe000e014, 100).unwrap();
    s.cpu_write32(0xe000e010, 7).unwrap();
    let mut b = s.fork().unwrap();
    for end in [5, 50, 101, 150, 1024] {
        while s.current_tick() < Tick(end) {
            assert!(s.step_one(), "{:?}", s.halt_reason());
        }
        b.run_until(Tick(end));
        assert!(
            s.save_state().unwrap() == b.save_state().unwrap(),
            "tick {end}"
        );
    }
    assert_eq!(b.sys_clk_hz(), 80_000_000);
    assert!(b.cpu().r[7] > 0x200);
    assert!(b.batched_ticks() > 0);
}

#[test]
fn poll_and_sleep_fast_forward_respect_deadlines() {
    // LDR, LSLS, BPL polling LSERDY before WFI.
    let mut s = common::program(&[0x6801, 0x0789, 0xd5fc, 0xbf30, 0xe7fe]);
    s.cpu_mut().r[0] = RCC_BASE + 0x90;
    s.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
    s.cpu_write32(PWR_BASE, 0x300).unwrap();
    s.cpu_write32(RCC_BASE + 0x90, 1).unwrap();
    s.cpu_write32(0xe000e014, 250).unwrap();
    s.cpu_write32(0xe000e010, 7).unwrap();
    let mut b = s.fork().unwrap();
    b.run_until(Tick(300));
    for _ in 0..300 {
        assert!(s.step_one());
    }
    assert!(b.poll_ff_ticks() > 0);
    assert!(b.sleep_ff_ticks() > 0);
    assert!(b.save_state().unwrap() == s.save_state().unwrap());
}

#[test]
fn stop0_pll_restart() {
    use mimop_stm32l476::gpio::PortId;
    let mut s = common::program(&[0xe7fe, 0xbf30, 0xe7fe]);
    s.cpu_mut().primask = true;
    for (a, v) in [
        (0xe000ed10, 4),
        (RCC_BASE + 0x4c, 1),
        (GPIOA_BASE, 0),
        (EXTI_BASE, 1),
        (EXTI_BASE + 8, 1),
        (0xe000e100, 1 << 6),
        (FLASH_INTERFACE_BASE, 4),
        (RCC_BASE + 12, 0x01002801),
        (RCC_BASE, 0x01000063),
        (RCC_BASE + 8, 3),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(50));
    assert_eq!(s.sys_clk_hz(), 80000000);
    s.cpu_mut().set_pc(FLASH_BASE + 0x1a2);
    let mut b = s.fork().unwrap();
    for end in [51, 500, 512] {
        if end == 512 {
            for x in [&mut s, &mut b] {
                x.bus_mut().set_external(PortId::A, 0, Some(true));
            }
        }
        while s.current_tick() < Tick(end) {
            assert!(s.step_one());
        }
        b.run_until(Tick(end));
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
    }
    assert_eq!(s.sys_clk_hz(), 4000000);
    assert_eq!(s.cpu_read32(RCC_BASE).unwrap() & 0x03000000, 0);
}

#[test]
fn sram2_code_tracks_stores_through_either_window() {
    // RM0351 §2. Both windows name the same final word of SRAM2.
    let mut s = common::program(&[0xe7fe]);
    let a = SRAM2_BASE + SRAM2_SIZE - 4;
    let b = SRAM2_ALIAS_BASE + SRAM2_SIZE - 4;
    for (pc, store) in [(a, b), (b, a)] {
        s.cpu_mut().set_pc(pc);
        for imm in 1..=3 {
            s.cpu_write32(store, 0xe7fd_2000 | imm).unwrap();
            s.run_until(Tick(s.current_tick().0 + 8));
            assert_eq!(s.cpu().r[0], imm);
            assert_eq!(s.cpu().pc(), pc);
        }
    }
}

#[test]
fn polling_without_interrupts_observes_the_first_timer_transition() {
    // RM0351 TIM6. PSC is buffered until UG, UIF can rise with UIE clear.
    for off in [16, 36] {
        let mut s = common::program(&[0x6801, 0x2900, 0xd0fc, 0xe7fe]);
        s.cpu_mut().r[0] = TIM6_BASE + off;
        s.cpu_write32(RCC_BASE + 0x58, 1 << 4).unwrap();
        for (reg, v) in [(40, 63), (44, 2), (20, 1), (16, 0), (0, 1)] {
            s.cpu_write32(TIM6_BASE + reg, v).unwrap();
        }
        let mut b = s.fork().unwrap();
        for end in [62, 67, 191, 196] {
            while s.current_tick() < Tick(end) {
                assert!(s.step_one());
            }
            b.run_until(Tick(end));
            assert!(
                s.save_state().unwrap() == b.save_state().unwrap(),
                "{off} at {end}"
            );
        }
        assert!(b.poll_ff_ticks() > 0);
        assert_eq!(b.cpu().r[1], 1);
    }
}

#[test]
fn sliced_wfe_rechecks_host_edges_and_exact_deadlines() {
    use mimop_stm32l476::gpio::PortId;
    let mut s = common::program(&[0xbf20, 0x2001, 0xbf30, 0xe7fe]);
    s.cpu_mut().primask = true;
    for (a, v) in [
        (RCC_BASE + 0x4c, 1),
        (GPIOA_BASE, 0),
        (EXTI_BASE + 4, 1),
        (EXTI_BASE + 8, 1),
        (0xe000_e014, 99),
        (0xe000_e010, 7),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    let mut b = s.fork().unwrap();
    for end in [1, 5, 20, 50, 51, 52, 99, 100, 101] {
        if end == 51 {
            for x in [&mut s, &mut b] {
                x.bus_mut().set_external(PortId::A, 0, Some(true));
            }
        }
        while s.current_tick() < Tick(end) {
            assert!(s.step_one());
        }
        b.run_until(Tick(end));
        assert!(
            s.save_state().unwrap() == b.save_state().unwrap(),
            "tick {end}"
        );
    }
    assert_eq!(b.cpu().r[0], 1);
    assert!(!b.is_sleeping());
}

#[test]
fn usart_isr_laps_stop_for_rxne_and_rdr_clears_the_line() {
    use mimop_stm32l476::usart::UsartId;
    // RM0351 USART_ISR.RXNE is stable until frame completion or RDR access.
    let mut s = common::program(&[0x6801, 0x0689, 0xd5fc, 0x6882, 0xe7fe]);
    s.cpu_mut().r[0] = USART2_BASE + 0x1c;
    s.cpu_write32(RCC_BASE + 0x58, 1 << 17).unwrap();
    s.cpu_write32(USART2_BASE + 12, 32).unwrap();
    s.cpu_write32(USART2_BASE, 0x25).unwrap();
    assert!(
        s.bus_mut()
            .usart_mut(UsartId::Usart2)
            .push_rx(0x5a, Tick(100))
    );
    let mut b = s.fork().unwrap();
    for end in [419, 420, 430] {
        while s.current_tick() < Tick(end) {
            assert!(s.step_one());
        }
        b.run_until(Tick(end));
        assert!(
            s.save_state().unwrap() == b.save_state().unwrap(),
            "tick {end}"
        );
        assert_eq!(b.snapshot().scs.nvic_line[1] & (1 << 6) != 0, end == 420);
    }
    assert_eq!(b.cpu().r[2], 0x5a);
    assert!(b.poll_ff_ticks() > 300);
}

#[test]
fn apb2_timer_irq_delivery() {
    for (base, bit, irq, ie) in [(TIM16_BASE, 17, 25, 1), (TIM1_BASE, 11, 27, 2)] {
        let mut s = common::timer_irq(base, bit, irq, ie);
        let mut b = s.fork().unwrap();
        for end in [89, 90, 100, 205, 330] {
            while s.current_tick() < Tick(end) {
                assert!(s.step_one());
            }
            b.run_until(Tick(end));
            assert!(
                s.save_state().unwrap() == b.save_state().unwrap(),
                "tick {end}"
            );
        }
        assert_eq!(b.cpu().r[7], 3);
    }
}

#[test]
fn adc_poll_and_irq_deadlines() {
    for (index, irq) in [(0, 18), (1, 18), (2, 47)] {
        let a = ADC1_BASE + 256 * index;
        let mut s = common::program(&[0xe7fe, 0x6801, 0x0749, 0xd5fc, 0x6842, 0xe7fe]);
        s.cpu_mut().r[0] = a;
        for (addr, v) in [
            (RCC_BASE + 0x4c, 8192),
            (ADC_COMMON_BASE + 8, 1 << 16),
            (a + 8, 1 << 28),
            (a + 48, 64),
            (a + 20, 7 << 3),
            (a + 4, 4),
        ] {
            s.cpu_write32(addr, v).unwrap();
        }
        let mut b = s.fork().unwrap();
        for (end, cmd) in [
            (80, 0),
            (196, 1 << 31),
            (200, 1),
            (852, 5),
            (854, 0),
            (910, 0),
        ] {
            if cmd != 0 {
                for x in [&mut s, &mut b] {
                    x.cpu_write32(a + 8, 1 << 28 | cmd).unwrap();
                    if cmd == 5 {
                        x.cpu_mut().set_pc(FLASH_BASE + 0x1a2);
                    }
                }
            }
            while s.current_tick() < Tick(end) {
                assert!(s.step_one(), "{:?}", s.halt_reason());
            }
            b.run_until(Tick(end));
            assert!(
                s.save_state().unwrap() == b.save_state().unwrap(),
                "tick {end}"
            );
            let pending = b.cpu_read32(0xe000e200 + 4 * (irq / 32)).unwrap() & (1 << (irq % 32));
            assert_eq!(pending != 0, end >= 853);
        }
        assert!(b.poll_ff_ticks() > 0);
        assert_eq!(b.cpu().r[2], 4);
        // A destructive DR read must lower the sampled level before ICPR.
        b.cpu_read32(a + 64).unwrap();
        b.cpu_write32(0xe000e280 + 4 * (irq / 32), 1 << (irq % 32))
            .unwrap();
        b.run_until(Tick(920));
        assert_eq!(
            b.cpu_read32(0xe000e200 + 4 * (irq / 32)).unwrap() & (1 << (irq % 32)),
            0
        );
    }
}

#[test]
fn gated_adc_resumes_conversion_at_the_same_tick_after_restore() {
    let mut stepped = common::program(&[0xe7fe]);
    let mut batched = stepped.fork().unwrap();
    let gate = RCC_BASE + 0x4c;
    let cr = ADC1_BASE + 8;
    let regulator = 1 << 28;
    for x in [&mut stepped, &mut batched] {
        x.cpu_write32(gate, 1 << 13).unwrap();
        x.cpu_write32(ADC_COMMON_BASE + 8, 1 << 16).unwrap();
        x.cpu_write32(ADC1_BASE + 48, 64).unwrap();
        x.cpu_write32(cr, regulator).unwrap();
    }
    for end in [80, 84, 90, 130, 190, 198, 199] {
        while stepped.current_tick() < Tick(end) {
            assert!(stepped.step_one());
        }
        batched.run_until(Tick(end));
        for x in [&mut stepped, &mut batched] {
            match end {
                80 => x.cpu_write32(cr, regulator | 1).unwrap(),
                84 => x.cpu_write32(cr, regulator | 5).unwrap(),
                90 => {
                    assert_eq!(x.bus().next_event(), Some(Tick(99)));
                    x.cpu_write32(gate, 0).unwrap();
                }
                130 => {
                    assert_eq!(x.bus().next_event(), None);
                    x.cpu_write32(gate, 1).unwrap();
                }
                190 => {
                    x.cpu_write32(gate, 1 << 13).unwrap();
                    assert_eq!(x.bus().next_event(), Some(Tick(199)));
                }
                _ => assert_eq!(x.cpu_read32(ADC1_BASE).unwrap() & 4 != 0, end == 199),
            }
        }
        let saved = batched.save_state().unwrap();
        assert!(stepped.save_state().unwrap() == saved, "tick {end}");
        if end == 130 {
            batched.restore_state(&saved).unwrap();
        }
    }
}
