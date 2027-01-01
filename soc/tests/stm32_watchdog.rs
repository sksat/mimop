fn boot(mut s: System) -> System {
    let mut flash = [0u8; 128];
    flash[..4].copy_from_slice(&0x2000_1000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[64..66].copy_from_slice(&0xe7feu16.to_le_bytes());
    s.bus_mut().load_flash(0, &flash);
    s.reset().unwrap();
    s
}
#[test]
fn independent_reset_survives_restore() {
    let mut s = system();
    const RLR: u32 = KR + 8;
    for (a, v) in [(KR, 0xcccc), (KR, 0x5555), (RLR, 3), (KR, 0xaaaa)] {
        s.bus_mut().write32(&(), a, v).unwrap();
    }
    s.run_until(Tick(137));
    let mut other = system();
    other.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(40000));
    for _ in 137..40000 {
        other.step_one();
    }
    for sys in [&mut s, &mut other] {
        assert_ne!(
            sys.bus_mut().read32(&(), RESET_FLAGS).unwrap() & IWDGRSTF,
            0
        );
    }
}

fn enable(s: &mut System) {
    let b = s.bus_mut();
    if let Some(gcr) = RCC_GCR {
        const WW1RSC: u32 = 1;
        b.write32(&(), gcr, WW1RSC).unwrap();
    }
    b.write32(&(), APB_ENR, WWDGEN).unwrap();
}
const WDGA: u32 = 1 << 7;
const T6: u32 = 1 << 6;
#[test]
fn window_reset_and_apb_gate() {
    let mut s = system();
    enable(&mut s);
    let b = s.bus_mut();
    b.write32(&(), WWDG, WDGA | T6 | 1).unwrap();
    b.write32(&(), APB_ENR, 0).unwrap();
    s.run_until(Tick(9000));
    let b = s.bus_mut();
    b.write32(&(), APB_ENR, WWDGEN).unwrap();
    assert_eq!(b.read32(&(), WWDG).unwrap(), WDGA | T6 | 1);
    s.run_until(Tick(13100));
    assert_eq!(s.bus_mut().read32(&(), WWDG).unwrap(), WDGA | T6);
    assert_eq!(s.bus_mut().read32(&(), WWDG + 8).unwrap(), 1);
    s.run_until(Tick(18000));
    assert_ne!(s.bus_mut().read32(&(), RESET_FLAGS).unwrap() & WWDGRSTF, 0);
}

#[test]
fn debug_time_obeys_freeze() {
    use mimop::debug::DebugTarget;
    let mut s = system();
    enable(&mut s);
    let b = s.bus_mut();
    b.write32(&(), DBG_FREEZE, DBG_WWDG).unwrap();
    b.write32(&(), WWDG, WDGA | T6).unwrap();
    s.run_until(Tick(100));
    s.halt(0);
    s.run_until(Tick(10000));
    assert_eq!(s.bus_mut().read32(&(), WWDG).unwrap(), WDGA | T6);
    s.bus_mut().write32(&(), DBG_FREEZE, 0).unwrap();
    s.run_until(Tick(14500));
    assert_ne!(s.bus_mut().read32(&(), RESET_FLAGS).unwrap() & WWDGRSTF, 0);
}

#[test]
fn early_warning_pends_irq_zero() {
    const NVIC_ISPR0: u32 = 0xe000_e200;
    const CFR: u32 = WWDG + 4;
    const EWI: u32 = 1 << 9;
    const WINDOW: u32 = 0x7f;
    let mut s = system();
    enable(&mut s);
    s.cpu_write32(CFR, EWI | WINDOW).unwrap();
    s.cpu_write32(WWDG, WDGA | T6 | 1).unwrap();
    s.run_until(Tick(4096));
    assert_eq!(s.cpu_read32(NVIC_ISPR0).unwrap() & 1, 1);
}

#[test]
fn observer_sees_watchdog_reset() {
    use mimop::exec_observe::{ExecEvent, RecordingObserver};
    let mut s = system();
    enable(&mut s);
    s.bus_mut().write32(&(), WWDG, WDGA | T6).unwrap();
    let mut obs = RecordingObserver::default();
    for _ in 0..4100 {
        s.step_one_observed(&mut obs);
    }
    assert!(
        obs.events
            .iter()
            .any(|e| matches!(e, ExecEvent::CoreReset { .. }))
    );
    assert_eq!(s.last_watchdog_reset(), Some(("WWDG", Tick(4096))));
}
include!("stm32_narrow.rs");
