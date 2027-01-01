// APB bridge: RM0008 §3.1, RM0383 §2.1.7, RM0390 §2.1.8,
// RM0444 §2.1, RM0351 §2.1.6, RM0433 §§2.1.3, 16.4.6.
// WWDG accepts halfwords (respectively §§20.6, 16.6, 21.6, 29.5, 37.5, 44.5).
#[test]
fn narrow_apb_control_and_read_lanes() {
    use mimop::debug::DebugTarget;
    let mut s = system();
    enable(&mut s);
    for (lane, value) in [(0, 0x43), (1, 0x42), (2, 0x41), (3, 0x44)] {
        assert_eq!(s.write_memory(WWDG + lane, &[value]), 1);
        let b = s.bus_mut();
        assert_eq!(b.read32(&(), WWDG).unwrap(), u32::from(value));
        assert_eq!(b.read8(&(), WWDG + 1).unwrap(), 0);
        assert_eq!(b.read16(&(), WWDG + 2).unwrap(), 0);
    }
    s.bus_mut().write16(&(), WWDG, 0xc3).unwrap();
    let mut seed = 0xa49db771u32;
    let mut t = 0;
    let mut stepped = system();
    stepped.restore_state(&s.save_state().unwrap()).unwrap();
    for i in 0..16 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = 256 + (seed >> 22);
        s.run_until(Tick(t + u64::from(n)));
        t += u64::from(n);
        for _ in 0..n {
            stepped.step_one();
        }
        for off in [0, 4, 8] {
            assert_eq!(
                s.bus_mut().read32(&(), WWDG + off).unwrap(),
                stepped.bus_mut().read32(&(), WWDG + off).unwrap()
            );
        }
        if i == 6 {
            let state = s.save_state().unwrap();
            s = system();
            s.restore_state(&state).unwrap();
        }
    }
    assert!(s.save_state().unwrap() == stepped.save_state().unwrap());
    assert!(s.bus_mut().read32(&(), WWDG).unwrap() < 0xc3);
}

// RM0008 §§3.1,9.2 put GPIO on APB2. RM0383 §8.4, RM0390 §7.4,
// RM0444 §7.5, RM0351 §8.5 and RM0433 §11.4 give GPIO byte lanes.
#[test]
fn gpio_bridge_and_native_lanes() {
    let (gate, enable, port, apb) = match APB_ENR {
        0x4002_101c => (0x4002_1018, 4, 0x4001_0800, true),
        0x4002_3840 => (0x4002_3830, 1, 0x4002_0000, false),
        0x4002_103c => (0x4002_1034, 1, 0x5000_0000, false),
        0x4002_1058 => (0x4002_104c, 1, 0x4800_0000, false),
        0x5802_44e4 => (0x5802_44e0, 1, 0x5802_0000, false),
        _ => unreachable!(),
    };
    let mut s = system();
    let b = s.bus_mut();
    b.write32(&(), gate, enable).unwrap();
    let reg = port + if apb { 0 } else { 0x20 };
    b.write32(&(), reg, 0x4444_4444).unwrap();
    for (offset, bytes, replicated, native) in [
        (1, 1, 0x1111_1111, 0x4444_1144),
        (2, 2, 0x2221_2221, 0x2221_1144),
    ] {
        if bytes == 1 {
            b.write8(&(), reg + offset, 0x11).unwrap();
        } else {
            b.write16(&(), reg + offset, 0x2221).unwrap();
        }
        let want = if apb { replicated } else { native };
        assert_eq!(b.read32(&(), reg).unwrap(), want);
        assert_eq!(b.read16(&(), reg + 2).unwrap(), (want >> 16) as u16);
        assert_eq!(b.read8(&(), reg + 1).unwrap(), (want >> 8) as u8);
    }
}

// RM0008 §3.1, RM0383 §2.1.7, RM0390 §2.1.8, RM0444 §2.1,
// RM0351 §2.1.6, RM0433 §16.4.6. MEM-AP must issue one sized transfer.
#[test]
fn debug_port_keeps_transfer_width() {
    use mimop_stm32_common::bmp::{DapTarget, Target};
    let mut s = system();
    enable(&mut s);
    let mut port = Target::new(s);
    assert!(port.write(0, WWDG + 1, &[0x49]));
    let mut data = [0; 2];
    assert!(port.read(0, WWDG, &mut data));
    assert_eq!(data, [0x49, 0]);
}
