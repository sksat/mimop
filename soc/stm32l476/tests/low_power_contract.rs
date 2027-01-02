mod common;
use mimop::{state::SaveState, time::Tick};
use mimop_stm32l476::{gpio::PortId, memory_map::*, system::Stm32l476System, usart::UsartId};
fn deep(hint: u16, mode: u32) -> Stm32l476System {
    let mut s = common::program(&[hint, 0x2001, 0xe7fe]);
    s.cpu_mut().primask = true;
    for (a, v) in [
        (0xe000ed10, 4),
        (RCC_BASE + 0x58, 1 << 28 | 1 << 4),
        (PWR_BASE, 0x200 | mode),
        (RCC_BASE + 0x60, 1),
        (SYSCFG_BASE + 20, 2 << 4),
        (RCC_BASE + 0x4c, 4),
        (GPIOC_BASE, 0),
        (EXTI_BASE + 12, 1 << 13),
        (EXTI_BASE, 1 << 13),
        (0xe000e104, 1 << 8),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().set_external(PortId::C, 13, Some(true));
    s
}
fn edge(s: &mut Stm32l476System) {
    s.bus_mut().set_external(PortId::C, 13, Some(false));
}
#[test]
fn stop2_freezes_systick_timer_and_dma() {
    let mut s = deep(0xbf30, 2);
    for (a, v) in [
        (RCC_BASE, 0x79),
        (0xe000e014, 20),
        (0xe000e010, 7),
        (TIM6_BASE + 44, 4),
        (TIM6_BASE + 12, 1),
        (TIM6_BASE, 1),
        (RCC_BASE + 0x60, 1 | (1 << 18)),
        (TIM17_BASE + 44, 4),
        (TIM17_BASE, 1),
        (RCC_BASE + 0x48, 1),
        (DMA1_BASE + 12, 4),
        (DMA1_BASE + 16, SRAM_BASE),
        (DMA1_BASE + 20, SRAM_BASE + 8),
        (DMA1_BASE + 8, 0x4001),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert!(s.step_one());
    let cvr = s.snapshot().scs.systick_cvr;
    s.run_until(Tick(10000));
    assert!(s.is_sleeping());
    assert_eq!(s.sleep_ff_ticks(), 9999);
    assert_eq!(s.snapshot().scs.systick_cvr, cvr);
    assert_eq!(s.cpu_read32(TIM6_BASE + 36), Ok(1));
    assert_eq!(s.cpu_read32(TIM17_BASE + 36), Ok(1));
    assert_eq!(s.cpu_read32(DMA1_BASE + 12), Ok(3));
    let mut b = Stm32l476System::new(false);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    for x in [&mut s, &mut b] {
        edge(x);
        x.run_until(Tick(10003));
        assert_eq!(x.cpu().r[0], 1);
        assert_eq!(x.sys_clk_hz(), 8000000);
        assert_eq!(x.cpu_read32(TIM6_BASE + 16), Ok(0));
        x.run_until(Tick(10004));
        assert_eq!(x.cpu_read32(TIM6_BASE + 16), Ok(1));
        assert_eq!(x.cpu_read32(TIM17_BASE + 36), Ok(0));
    }
    assert!(s.save_state().unwrap() == b.save_state().unwrap());
}
#[test]
fn event_only_stop1_and_hsi_wakeup() {
    let mut s = deep(0xbf20, 1);
    s.cpu_write32(EXTI_BASE, 0).unwrap();
    s.cpu_write32(EXTI_BASE + 4, 1 << 13).unwrap();
    s.cpu_write32(RCC_BASE + 8, 1 << 15).unwrap();
    s.run_until(Tick(90));
    assert!(s.is_sleeping());
    edge(&mut s);
    assert!(s.step_one());
    assert_eq!(s.sys_clk_hz(), 16000000);
    assert_eq!(s.cpu_read32(RCC_BASE + 8).unwrap() & 12, 4);
    assert_eq!(s.cpu_read32(0xe000e204), Ok(0));
}
#[test]
fn pending_wfi_and_event_register_skip_stop() {
    let mut s = deep(0xbf30, 3);
    edge(&mut s);
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    let mut s = deep(0xbf20, 3);
    s.bus_mut().load_flash(0x1a0, &[0x40, 0xbf, 0x20, 0xbf]);
    s.run_until(Tick(2));
    assert!(!s.is_sleeping() && !s.is_halted());
}
#[test]
fn unsupported_modes() {
    for (mode, label) in [(5, "LPMS"), (7, "LPMS"), (2, "LPR")] {
        let mut s = deep(0xbf30, mode);
        if mode == 2 {
            s.cpu_write32(RCC_BASE, 0x59).unwrap();
            s.cpu_write32(PWR_BASE, 0x4202).unwrap();
        }
        assert!(!s.step_one());
        assert!(s.halt_reason().unwrap().contains(label));
    }
}
#[test]
fn lpuart_lse_9600_stop2_direct_line() {
    for (wus, imr, due) in [(2, 1 << 31, 200), (3, 1 << 31, 4367), (3, 0, 4367)] {
        let mut s = deep(0xbf30, 2);
        s.bus_mut().load_flash(0x1a0, &[0xfe, 0xe7]);
        s.cpu_write32(PWR_BASE, 0x302).unwrap();
        s.cpu_write32(RCC_BASE + 0x90, 1).unwrap();
        s.run_until(Tick(100));
        s.bus_mut().load_flash(0x1a0, &[0x30, 0xbf]);
        for (a, v) in [
            (EXTI_BASE, imr),
            (0xe000e108, 1 << 6),
            (GPIOC_BASE, 2),
            (GPIOC_BASE + 32, 8),
            (RCC_BASE + 0x5c, 1),
            (RCC_BASE + 0x88, 3 << 10),
            (LPUART1_BASE + 12, 874),
            (LPUART1_BASE + 8, wus << 20 | 1 << 22),
            (LPUART1_BASE, 7),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        assert_eq!(s.bus().usart(UsartId::Lpuart1).frame_ticks(), Some(4167));
        assert!(s.push_rx_on_pin(PortId::C, 0, 65, Tick(200)));
        s.run_until(Tick(due - 1));
        assert!(s.is_sleeping(), "{:?}", s.halt_reason());
        let mut b = s.fork().unwrap();
        for x in [&mut s, &mut b] {
            x.run_until(Tick(due));
            assert_eq!(x.is_sleeping(), imr == 0);
            x.run_until(Tick(4368));
            assert_eq!(x.cpu_read32(LPUART1_BASE + 36), Ok(65));
        }
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
    }
}

#[test]
fn usart2_hsi_request_only_in_stop0_and_stop1() {
    for mode in 0..=2 {
        let mut s = deep(0xbf30, mode);
        for (a, v) in [
            (EXTI_BASE, 1 << 27),
            (0xe000e104, 1 << 6),
            (RCC_BASE + 0x4c, 5),
            (GPIOA_BASE, 2 << 6),
            (GPIOA_BASE + 32, 7 << 12),
            (RCC_BASE + 0x58, 1 << 17),
            (RCC_BASE + 0x88, 2 << 2),
            (USART2_BASE + 12, 160),
            (USART2_BASE + 8, 3 << 20 | 1 << 22),
            (USART2_BASE, 7),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(9));
        assert!(s.push_rx_on_pin(PortId::A, 3, 43, Tick(20)));
        let mut b = s.fork().unwrap();
        b.run_until(Tick(420));
        while s.current_tick() < Tick(420) {
            assert!(s.step_one());
        }
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
        assert_eq!(s.is_sleeping(), mode == 2);
        assert_eq!(
            s.cpu_read32(USART2_BASE + 36),
            Ok(if mode == 2 { 0 } else { 43 })
        );
        assert_eq!(s.cpu_read32(RCC_BASE).unwrap() & 0x500, 0);
    }
}
#[test]
fn pclk_frames_suspend_and_gated_receiver_misses_starts() {
    let mut s = deep(0xbf30, 2);
    for (a, v) in [
        (RCC_BASE + 0x4c, 5),
        (GPIOA_BASE, 2 << 4 | 2 << 6),
        (GPIOA_BASE + 32, 7 << 8 | 7 << 12),
        (RCC_BASE + 0x58, 1 << 17),
        (USART2_BASE + 12, 16),
        (USART2_BASE, 13),
        (USART2_BASE + 40, 65),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    // A missed start must leave no queued input or suspended shift, even
    // if the host takes a checkpoint on this same tick.
    let before = s.save_state().unwrap();
    assert!(s.push_rx_on_pin(PortId::A, 3, 42, Tick(100)));
    assert!(s.save_state().unwrap() == before);
    assert!(s.inject_rx_on_pin(PortId::A, 3, 43));
    s.run_until(Tick(1000));
    assert_eq!(s.cpu_read32(USART2_BASE + 28).unwrap() & 32, 0);
    edge(&mut s);
    s.run_until(Tick(1010));
    assert!(s.push_rx_on_pin(PortId::A, 3, 44, Tick(1010)));
    s.run_until(Tick(1170));
    assert_eq!(s.cpu_read32(USART2_BASE + 36), Ok(44));
    s.run_until(Tick(1319));
    assert_eq!(s.cpu_read32(USART2_BASE + 28).unwrap() & 32, 0);
    assert_eq!(s.bus_mut().take_tx_on_pin(PortId::A, 2)[0].end, Tick(1319));
}
#[test]
fn wake_pin_flags_are_independent_of_exti() {
    let mut s = deep(0xbf30, 2);
    s.cpu_write32(PWR_BASE + 8, 2).unwrap();
    s.cpu_write32(PWR_BASE + 12, 2).unwrap();
    s.run_until(Tick(20));
    edge(&mut s);
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(PWR_BASE + 16), Ok(2));
    s.cpu_write32(PWR_BASE + 24, 2).unwrap();
    assert_eq!(s.cpu_read32(PWR_BASE + 16), Ok(0));
}
#[test]
fn final_exception_return_enters_stop() {
    use mimop_stm32l476::sleep::{PowerState, StopMode};
    let mut s = deep(0xbf30, 1);
    s.cpu_mut().primask = false;
    s.cpu_write32(0xe000ed10, 6).unwrap();
    s.cpu_write32(0xe000e204, 1 << 8).unwrap();
    s.run_until(Tick(10));
    assert_eq!(s.executed_instructions(), 2);
    assert_eq!(
        s.power_state(),
        PowerState::Stop {
            mode: StopMode::Stop1
        }
    );
}

#[test]
fn lse_startup_can_finish_in_stop() {
    let mut s = deep(0xbf30, 2);
    for (a, v) in [
        (PWR_BASE, 0x302),
        (RCC_BASE + 0x90, 1),
        (EXTI_BASE, 1 << 31),
        (0xe000e108, 1 << 6),
        (GPIOC_BASE, 2),
        (GPIOC_BASE + 32, 8),
        (RCC_BASE + 0x5c, 1),
        (RCC_BASE + 0x88, 3 << 10),
        (LPUART1_BASE + 12, 874),
        (LPUART1_BASE + 8, 2 << 20 | 1 << 22),
        (LPUART1_BASE, 7),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    assert!(s.push_rx_on_pin(PortId::C, 0, 65, Tick(200)));
    s.run_until(Tick(199));
    assert!(s.is_sleeping());
    assert_eq!(s.cpu_read32(RCC_BASE + 0x90).unwrap() & 2, 2);
    s.run_until(Tick(200));
    assert!(!s.is_sleeping());
}

#[test]
fn stop_freezes_debug_cycle_counter() {
    let mut s = deep(0xbf30, 0);
    s.cpu_write32(0xe000_edfc, 1 << 24).unwrap();
    s.cpu_write32(0xe000_1000, 1).unwrap();
    s.run_until(Tick(2000));
    assert_eq!(s.cpu_read32(0xe000_1004), Ok(1));
    edge(&mut s);
    s.run_until(Tick(2003));
    assert_eq!(s.cpu_read32(0xe000_1004), Ok(4));
}

#[test]
fn stop_suspends_adc_pipeline_and_discards_sai_locks() {
    for mode in 0..=2 {
        let mut s = deep(0xbf30, mode);
        s.cpu_mut().set_pc(FLASH_BASE + 0x1a4);
        for (a, v) in [
            (RCC_BASE + 0x4c, 8196),
            (RCC_BASE + 12, 1),
            (RCC_BASE + 16, 0x01001400),
            (RCC_BASE + 20, 0x01001400),
            (RCC_BASE, 0x14000063),
            (ADC_COMMON_BASE + 8, 1 << 16),
            (ADC1_BASE + 48, 64),
            (ADC1_BASE + 8, 1 << 28),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(80));
        s.cpu_write32(ADC1_BASE + 8, 1 << 28 | 1).unwrap();
        s.run_until(Tick(84));
        s.cpu_write32(ADC1_BASE + 8, 1 << 28 | 5).unwrap();
        s.cpu_write32(ADC2_BASE + 8, 1 << 28).unwrap();
        s.cpu_mut().set_pc(FLASH_BASE + 0x1a0);
        s.run_until(Tick(1085));
        assert!(s.is_sleeping());
        assert_eq!(s.cpu_read32(RCC_BASE).unwrap() & 0x3c000000, 0);
        let mut b = s.fork().unwrap();
        for x in [&mut s, &mut b] {
            edge(x);
            x.run_until(Tick(1098));
            assert_eq!(x.cpu_read32(ADC1_BASE), Ok(3));
            x.run_until(Tick(1099));
            assert_eq!(x.cpu_read32(ADC1_BASE), Ok(15));
            assert_eq!(x.bus().next_event(), Some(Tick(1164)));
        }
        assert!(s.save_state().unwrap() == b.save_state().unwrap());
    }
}

#[test]
fn stop_during_adc_gating_counts_the_interval_once() {
    let mut s = deep(0xbf30, 2);
    let gate = RCC_BASE + 0x4c;
    s.cpu_write32(gate, 4 | 1 << 13).unwrap();
    s.cpu_write32(ADC1_BASE + 8, 1 << 28).unwrap();
    assert_eq!(s.bus().next_event(), Some(Tick(80)));
    s.cpu_write32(gate, 4).unwrap();
    s.run_until(Tick(500));
    assert!(s.is_sleeping());
    edge(&mut s);
    s.run_until(Tick(502));
    assert!(!s.is_sleeping());
    s.cpu_write32(gate, 4 | 1 << 13).unwrap();
    assert_eq!(s.bus().next_event(), Some(Tick(582)));
}

#[test]
fn stop2_freezes_in_flight_spi_and_i2c() {
    let mut s = deep(0xbf30, 2);
    for (a, v) in [
        (RCC_BASE + 0x60, 1 | 4096),
        (RCC_BASE + 0x58, (1 << 28) | (1 << 21)),
        (SPI1_BASE + 4, 0x1700),
        (SPI1_BASE, 0x344),
        (SPI1_BASE + 12, 0),
        (I2C1_BASE, 1),
        (I2C1_BASE + 4, 0x20a0),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(10000));
    assert!(s.is_sleeping());
    edge(&mut s);
    s.run_until(Tick(10014));
    assert_eq!(s.cpu_read32(SPI1_BASE + 8).unwrap() & 1, 0);
    s.run_until(Tick(10015));
    assert_eq!(s.cpu_read32(SPI1_BASE + 8).unwrap() & 1, 1);
    s.run_until(Tick(10018));
    assert_eq!(s.cpu_read32(I2C1_BASE + 24).unwrap() & 16, 0);
    s.run_until(Tick(10019));
    assert_eq!(s.cpu_read32(I2C1_BASE + 24).unwrap() & 16, 16);
}

#[test]
fn stop2_restore_preserves_remaining_spi_ticks() {
    use mimop_stm32l476::spi::{SpiComponent, SpiId};
    let mut live = deep(0xbf30, 2);
    live.attach_spi_component(SpiId::Spi1, SpiComponent::Loopback, None);
    live.cpu_write32(RCC_BASE + 0x60, 1 | (1 << 12)).unwrap();
    live.cpu_write32(SPI1_BASE, 0x344).unwrap();
    live.cpu_write32(SPI1_BASE + 12, 0xab03).unwrap();
    assert_eq!(live.bus().next_event(), Some(Tick(16)));
    assert!(live.step_one());
    live.run_until(Tick(100));
    assert!(live.is_sleeping());
    let mut restored = Stm32l476System::new(false);
    restored.restore_state(&live.save_state().unwrap()).unwrap();
    for machine in [&mut live, &mut restored] {
        edge(machine);
        machine.run_until(Tick(102));
        assert_eq!(machine.bus().next_event(), Some(Tick(115)));
        machine.run_until(Tick(115));
        assert_eq!(machine.bus().next_event(), Some(Tick(131)));
        machine.run_until(Tick(131));
        assert_eq!(machine.cpu_read32(SPI1_BASE + 12), Ok(0xab03));
    }
    assert_eq!(live.save_state().unwrap(), restored.save_state().unwrap());
}

#[test]
fn debug_halt_resumes_stop2_without_advancing_time() {
    use mimop::debug::{DebugTarget, StopReason};
    let mut s = deep(0xbf30, 2);
    s.cpu_write32(DBGMCU_BASE + 4, 2).unwrap();
    s.run_until(Tick(5));
    assert!(s.power_state().stopped());
    s.halt(0);
    assert_eq!(s.current_tick(), Tick(5));
    assert_eq!(s.power_state(), mimop_stm32l476::sleep::PowerState::Run);
    assert_eq!(s.single_step(0), StopReason::SingleStep);
    assert_eq!(s.cpu().r[0], 1);
}

#[test]
fn exception_entry_and_return_set_wfe_event_register() {
    let mut s = common::program(&[0xdf00, 0xbf20, 0xbf20]);
    s.bus_mut().load_flash(0x200, &[0x20, 0xbf, 0x70, 0x47]);
    assert!(s.step_one());
    assert!(s.event_register());
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
    assert!(s.step_one());
    assert!(s.event_register());
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
    assert!(s.step_one());
    assert!(s.is_sleeping());
}

#[test]
fn iwdg_in_standby_resets() {
    let mut s = deep(0xbf30, 3);
    const KR: u32 = 0x4000_3000;
    for (off, v) in [(0, 0xcccc), (0, 0x5555), (8, 3), (0, 0xaaaa)] {
        s.cpu_write32(KR + off, v).unwrap();
    }
    s.run_until(Tick(50000));
    assert_ne!(s.cpu_read32(RCC_BASE + 0x94).unwrap() & (1 << 29), 0);
}

#[test]
fn option_byte_freezes_independent_watchdog_in_stop() {
    let mut s = deep(0xbf30, 2);
    s.bus_mut().set_watchdog_options(false, true);
    for (off, v) in [(0, 0xcccc), (0, 0x5555), (8, 3), (0, 0xaaaa)] {
        s.cpu_write32(IWDG_BASE + off, v).unwrap();
    }
    s.run_until(Tick(50000));
    assert_eq!(s.cpu_read32(RCC_BASE + 0x94).unwrap() & (1 << 29), 0);
}

#[test]
fn reset_on_wkup2() {
    for mode in [3, 4] {
        let mut s = deep(0xbf30, mode);
        s.cpu_write32(PWR_BASE + 8, 2).unwrap();
        s.cpu_write32(PWR_BASE + 12, 2).unwrap();
        s.cpu_write32(SRAM_BASE, 42).unwrap();
        s.run_until(Tick(1_000_000_000));
        assert!(s.is_sleeping());
        let mut replay = s.fork().unwrap();
        for m in [&mut s, &mut replay] {
            edge(m);
            assert!(m.step_one(), "{:?}", m.halt_reason());
            assert_eq!(m.cpu_read32(SRAM_BASE), Ok(0));
            m.cpu_write32(RCC_BASE + 0x58, 1 << 28).unwrap();
            assert_eq!(
                m.cpu_read32(PWR_BASE + 16),
                Ok(if mode == 3 { 258 } else { 0 })
            );
            m.cpu_write32(PWR_BASE + 24, 258).unwrap();
            assert_eq!(m.cpu_read32(PWR_BASE + 16), Ok(0));
        }
    }
}

#[test]
fn debug_visibility_does_not_power_up_standby() {
    use mimop::debug::DebugTarget;
    for (mode, dbg, visible) in [(2, 0, false), (3, 0, false), (3, 4, true), (4, 4, false)] {
        let mut s = deep(0xbf30, mode);
        s.cpu_write32(DBGMCU_BASE + 4, dbg).unwrap();
        s.run_until(Tick(10));
        s.halt(0);
        assert_eq!(s.read_register(0, 0).is_some(), visible);
        assert!(s.is_sleeping());
    }
}

// RM0351 §39.4, wake-up from Stop on address match.
#[test]
fn stop_wakes_only_on_matching_i2c_address() {
    for addr in [40, 41] {
        let mut s = deep(0xbf30, 1);
        s.cpu_write32(RCC_BASE + 0x58, 1 << 28 | 1 << 21).unwrap();
        s.cpu_mut().primask = true;
        s.cpu_write32(RCC_BASE + 0x88, 2 << 12).unwrap();
        s.cpu_write32(I2C1_BASE + 8, 0x8050).unwrap();
        s.cpu_write32(I2C1_BASE, (1 << 18) | 9).unwrap();
        s.cpu_write32(0xe000e100, 1 << 31).unwrap();
        s.run_until(Tick(20));
        assert!(s.is_sleeping(), "{:?}", s.halt_reason());
        s.bus_mut()
            .i2c_transfer(
                mimop::board_io::I2cTransfer {
                    bus: 1,
                    address: addr,
                    write: vec![1],
                    read: 0,
                    restart: false,
                    hz: 100000,
                },
                1000000,
            )
            .unwrap();
        s.run_until(Tick(180));
        assert_eq!(s.is_sleeping(), addr != 40, "{:?}", s.halt_reason());
    }
}

// RM0351 §34.4.3. The LPTIM kernel can continue on LSI during Stop.
#[test]
fn lptim1_lsi_wakes_stop() {
    let mut s = deep(0xbf30, 1);
    let t = LPTIM1_BASE;
    for (a, v) in [
        (RCC_BASE + 0x58, 1 << 31 | 1 << 28),
        (RCC_BASE + 0x94, 6 << 8 | 1),
        (RCC_BASE + 0x88, 1 << 18),
        (t + 8, 2),
        (t + 16, 1),
        (t + 24, 10),
        (t + 16, 5),
        (0xe000e108, 2),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    assert!(s.is_sleeping(), "{:?}", s.halt_reason());
    s.run_until(Tick(4000));
    assert!(!s.is_sleeping(), "{:?}", s.halt_reason());
    assert_eq!(s.cpu_read32(t).unwrap() & 2, 2);
}

// RM0351 §34.4.11. Input 1 clocks the counter without an internal oscillator.
#[test]
fn lptim_counts_pulses_in_stop() {
    use mimop_stm32l476::gpio::PortId;
    let mut s = deep(0xbf30, 1);
    let t = LPTIM1_BASE;
    for (a, v) in [
        (RCC_BASE + 0x58, 1 << 31 | 1 << 28),
        (RCC_BASE + 0x4c, 2),
        (GPIOB_BASE, !0 ^ 1 << 10),
        (GPIOB_BASE + 0x20, 1 << 20),
        (t + 8, 2),
        (t + 12, 1),
        (t + 16, 1),
        (t + 24, 10),
        (t + 16, 5),
        (0xe000e108, 2),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(100));
    assert!(s.is_sleeping(), "{:?}", s.halt_reason());
    let mut pulses = 0;
    while s.is_sleeping() {
        pulses += 1;
        assert!(pulses < 30);
        for high in [true, false] {
            s.bus_mut().set_external(PortId::B, 5, Some(high));
            s.run_until(Tick(s.current_tick().0 + 500));
        }
    }
    // ENABLE and the start consume five edges. ARRM follows the match on 10.
    assert!((15..=17).contains(&pulses), "{pulses}");
    assert_ne!(s.cpu_read32(t).unwrap() & 2, 0);
}
