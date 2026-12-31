use mimop::time::Tick;
use mimop_stm32g071::{gpio::PortId, system::Stm32g071System as System};
const R: u32 = 0x40021000;
const P: u32 = 0x40007000;
fn machine(mode: u32) -> System {
    let mut s = System::new(None);
    s.bus_mut()
        .load_flash(0, &[0, 0x90, 0, 32, 9, 0, 0, 8, 48, 191, 254, 231]);
    s.reset().unwrap();
    for (a, v) in [
        (0xe000ed10, 4),
        (R + 0x3c, 1 << 28 | 1024),
        (P, 0x300 | mode),
        (0x20000000, 42),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s
}
#[test]
fn modes() {
    for mode in 0..8 {
        let mut s = machine(mode);
        s.cpu_write32(0xe000e014, 9).unwrap();
        s.cpu_write32(0xe000e010, 7).unwrap();
        s.run_until(Tick(1_000_000_000));
        if matches!(mode, 2 | 5..=7) {
            assert!(s.halt_reason().unwrap().contains("LPMS"));
        } else {
            assert!(s.is_sleeping(), "{:?}", s.halt_reason());
            assert_eq!(s.sleep_ff_ticks(), 999999999);
        }
    }
}
#[test]
fn wkup_reset() {
    for mode in [3, 4] {
        for (bit, port, pin) in [
            (1, PortId::A, 0),
            (2, PortId::C, 13),
            (8, PortId::A, 2),
            (16, PortId::C, 5),
            (32, PortId::B, 5),
        ] {
            let mut s = machine(mode);
            s.bus_mut().set_external(port, pin, Some(true));
            s.cpu_write32(P + 8, bit).unwrap();
            s.cpu_write32(P + 12, bit).unwrap();
            s.run_until(Tick(500));
            let mut fork = s.fork().unwrap();
            for m in [&mut s, &mut fork] {
                m.bus_mut().set_external(port, pin, Some(false));
                assert!(m.step_one(), "{:?}", m.halt_reason());
                assert_eq!(m.cpu_read32(0x20000000), Ok(0));
                m.cpu_write32(R + 0x3c, 1 << 28).unwrap();
                assert_eq!(
                    m.cpu_read32(P + 16),
                    Ok(if mode == 3 { 256 | bit } else { 0 })
                );
                m.cpu_write32(P + 24, 256 | bit).unwrap();
                assert_eq!(m.cpu_read32(P + 16), Ok(0));
            }
        }
    }
}
#[test]
fn rtc_timer() {
    let t = 0x40002800;
    for mode in [0, 1, 3] {
        let mut s = machine(mode);
        s.cpu_mut().primask = true;
        for (a, v) in [
            (0xe000e100, 4),
            (R + 0x60, 1),
            (R + 0x5c, 0x8200),
            (t + 36, 202),
            (t + 36, 83),
            (t + 20, 1),
            (t + 24, 0x4403),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(1999));
        assert!(s.is_sleeping());
        let mut fork = s.fork().unwrap();
        s.run_until(Tick(2000));
        assert!(fork.step_one());
        for m in [&mut s, &mut fork] {
            assert!(!m.is_sleeping(), "{mode}");
            assert_eq!(m.cpu_read32(0x20000000), Ok(if mode == 3 { 0 } else { 42 }));
        }
    }
}

#[test]
fn stop_usart_hsi_start_bit() {
    let u = 0x40004400;
    for mode in [0, 1] {
        let mut s = machine(mode);
        s.cpu_mut().primask = true;
        for (a, v) in [
            (0xe000e100, 1 << 28),
            (R + 0x34, 1),
            (0x50000000, 2 << 6),
            (0x50000020, 1 << 12),
            (R + 0x3c, 1 << 17 | 1 << 28),
            (R + 0x54, 2 << 2),
            (u + 12, 160),
            (u + 8, 2 << 20 | 1 << 22),
            (u, 7),
        ] {
            s.cpu_write32(a, v).unwrap();
        }
        s.run_until(Tick(5));
        assert!(s.bus_mut().push_rx_on_pin(PortId::A, 3, 43, Tick(20)));
        s.run_until(Tick(19));
        assert!(s.is_sleeping(), "{:?}", s.halt_reason());
        let mut b = s.fork().unwrap();
        s.run_until(Tick(20));
        assert!(b.step_one());
        for m in [&mut s, &mut b] {
            assert!(!m.is_sleeping());
            m.run_until(Tick(1620));
            assert_eq!(m.cpu_read32(u + 36), Ok(43));
        }
    }
}

// RM0444 §32.4, wake-up from Stop on address match.
#[test]
fn stop_wakes_only_on_matching_i2c_address() {
    for addr in [40, 41] {
        let mut s = machine(1);
        s.cpu_write32(R + 0x3c, 1 << 28 | 1 << 21).unwrap();
        s.cpu_mut().primask = true;
        s.cpu_write32(R + 0x54, 2 << 12).unwrap();
        s.cpu_write32(0x40005400 + 8, 0x8050).unwrap();
        s.cpu_write32(0x40005400, (1 << 18) | 9).unwrap();
        s.cpu_write32(0xe000e100, 1 << 23).unwrap();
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
