#[test]
fn deep_reset_cause_and_retention() {
    const PWR: u32 = 0x4000_7000;
    const SRAM: u32 = 0x2000_0000;
    for standby in [false, true] {
        let mut s = system();
        s.bus_mut().load_flash(64, &0xbf30u16.to_le_bytes());
        for (addr, value) in [
            (APB_ENR, 1 << 28),
            (PWR, if standby { STANDBY } else { STANDBY & !7 }),
            (SRAM, 42),
            (0xe000_ed10, 4),
            (KR, 0xcccc),
            (KR, 0x5555),
            (KR + 8, 3),
            (KR, 0xaaaa),
        ] {
            s.cpu_write32(addr, value).unwrap();
        }
        s.run_until(Tick(137));
        assert!(s.is_sleeping(), "{:?}", s.halt_reason());
        let mut replay = s.fork().unwrap();
        let mut halted = s.fork().unwrap();
        mimop::debug::DebugTarget::halt(&mut halted, 0);
        halted.run_until(Tick(40000));
        let mut pin = s.fork().unwrap();
        pin.reset().unwrap();
        assert_eq!(pin.cpu_read32(RESET_FLAGS).unwrap() & IWDGRSTF, 0);
        assert_eq!(pin.cpu_read32(SRAM), Ok(if standby { 0 } else { 42 }));
        s.run_until(Tick(40000));
        while replay.last_watchdog_reset().is_none() && replay.current_tick() < Tick(40000) {
            assert!(replay.step_one());
        }
        assert_eq!(s.last_watchdog_reset(), replay.last_watchdog_reset());
        assert_eq!(s.last_watchdog_reset(), halted.last_watchdog_reset());
        for m in [&mut s, &mut replay, &mut halted] {
            assert_ne!(m.cpu_read32(RESET_FLAGS).unwrap() & IWDGRSTF, 0);
            assert_eq!(m.cpu_read32(SRAM), Ok(if standby { 0 } else { 42 }));
            m.cpu_write32(APB_ENR, 1 << 28).unwrap();
            let flags = m.cpu_read32(PWR + STATUS).unwrap();
            assert_eq!(flags & SBF != 0, standby);
        }
    }
}

#[test]
fn halted_irq_in_run() {
    halted_irq(false);
}

#[test]
fn halted_irq_in_stop() {
    halted_irq(true);
}

fn halted_irq(stop: bool) {
    use mimop::debug::{DebugTarget, arm_reg};
    const TIM2: u32 = 0x4000_0000;
    const HANDLER: u32 = 0x0800_0060;
    const ISPR: u32 = 0xe000_e200;
    let mut s = system();
    s.bus_mut()
        .load_flash((16 + TIM2_IRQ) as usize * 4, &(HANDLER | 1).to_le_bytes());
    s.bus_mut().load_flash(0x60, &[0x2a, 0x20, 0xfe, 0xe7]);
    s.cpu_write32(0xe000_e100, 1 << TIM2_IRQ).unwrap();
    if stop {
        s.bus_mut().load_flash(64, &0xbf30u16.to_le_bytes());
        s.cpu_write32(0xe000_ed10, 4).unwrap();
    } else {
        for (addr, value) in [(APB_ENR, 1), (TIM2 + 44, 31), (TIM2 + 12, 1), (TIM2, 1)] {
            s.cpu_write32(addr, value).unwrap();
        }
    }
    s.run_until(Tick(10));
    s.halt(0);
    assert_eq!(s.is_sleeping(), stop);
    let cpu = s.cpu().clone();
    let stack = |m: &System| {
        (0x2000_0f80..0x2000_1000)
            .step_by(4)
            .map(|a| m.peek(a, 4).unwrap())
            .collect::<Vec<_>>()
    };
    let before = stack(&s);
    if stop {
        // TIM2 is gated in Stop. Pend the same IRQ directly through the NVIC.
        s.cpu_write32(ISPR, 1 << TIM2_IRQ).unwrap();
    }
    s.run_until(Tick(100));
    assert_eq!(s.current_tick(), Tick(100));
    assert_eq!(s.cpu(), &cpu);
    assert_eq!(stack(&s), before);
    assert!(!s.is_sleeping());
    let mut restored = system();
    restored.halt(0);
    restored.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(DebugTarget::is_halted(&restored, 0));
    assert_ne!(restored.cpu_read32(ISPR).unwrap() & (1 << TIM2_IRQ), 0);
    restored.run_until(Tick(150));
    assert_eq!(restored.cpu(), &cpu);
    assert_eq!(stack(&restored), before);
    restored.single_step(0);
    assert_eq!(restored.read_register(0, arm_reg::PC), Some(HANDLER));
    s.resume(0);
    s.run_until(Tick(101));
    assert_eq!(s.read_register(0, 0), Some(42));
}
