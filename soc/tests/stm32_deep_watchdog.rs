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
        let mut pin = s.fork().unwrap();
        pin.reset().unwrap();
        assert_eq!(pin.cpu_read32(RESET_FLAGS).unwrap() & IWDGRSTF, 0);
        assert_eq!(pin.cpu_read32(SRAM), Ok(if standby { 0 } else { 42 }));
        s.run_until(Tick(40000));
        while replay.last_watchdog_reset().is_none() && replay.current_tick() < Tick(40000) {
            assert!(replay.step_one());
        }
        assert_eq!(s.last_watchdog_reset(), replay.last_watchdog_reset());
        for m in [&mut s, &mut replay] {
            assert_ne!(m.cpu_read32(RESET_FLAGS).unwrap() & IWDGRSTF, 0);
            assert_eq!(m.cpu_read32(SRAM), Ok(if standby { 0 } else { 42 }));
            m.cpu_write32(APB_ENR, 1 << 28).unwrap();
            let flags = m.cpu_read32(PWR + STATUS).unwrap();
            assert_eq!(flags & SBF != 0, standby);
        }
    }
}
