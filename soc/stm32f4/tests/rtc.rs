use mimop::{bus::BusAccessor, state::SaveState, time::Tick};
use mimop_stm32f4::{bus::Stm32f411Bus, f446::Stm32f446System};
const R: u32 = 0x40023800;
const T: u32 = 0x40002800;
const P: u32 = 0x40007000;
const E: u32 = 0x40013c00;

#[test]
fn protection_and_domain_reset() {
    let mut b = Stm32f411Bus::new(None);
    b.write32(&(), R + 0x70, 0x8101).unwrap();
    assert_eq!(b.read32(&(), R + 0x70).unwrap(), 0);
    for (a, v) in [
        (R + 0x40, 1 << 28),
        (P, 256),
        (R + 0x70, 0x8101),
        (T + 0x50, 42),
        (T + 8, 32),
    ] {
        b.write32(&(), a, v).unwrap();
    }
    assert_eq!(b.read32(&(), T + 0x50).unwrap(), 42);
    assert_eq!(b.read32(&(), T + 8).unwrap() & 32, 0);
    b.set_now(Tick(16_010_000));
    assert_eq!(b.read32(&(), T).unwrap(), 1);
    b.write32(&(), R + 0x70, 1 << 16).unwrap();
    assert_eq!(b.read32(&(), T + 0x50).unwrap(), 0);
}

#[test]
fn wakeup_exti_and_replay() {
    let mut a = Stm32f446System::new(None);
    let mut flash = [0xff; 128];
    flash[..4].copy_from_slice(&0x20020000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x08000041u32.to_le_bytes());
    flash[64..66].copy_from_slice(&0xe7feu16.to_le_bytes());
    a.bus_mut().load_flash(0, &flash);
    a.reset().unwrap();
    for (addr, v) in [
        (R + 0x40, 1 << 28),
        (P, 256),
        (R + 0x74, 1),
        (R + 0x70, 0x8200),
        (T + 36, 202),
        (T + 36, 83),
        (T + 20, 1),
        (T + 0x50, 0x1234),
        (E, 1 << 22),
        (E + 8, 1 << 22),
        (T + 8, 0x4403),
    ] {
        a.bus_mut().write32(&(), addr, v).unwrap();
    }
    a.run_until(Tick(731));
    let mut b = Stm32f446System::new(None);
    b.restore_state(&a.save_state().unwrap()).unwrap();
    a.run_until(Tick(2000));
    for _ in 731..2000 {
        assert!(b.step_one());
    }
    for s in [&mut a, &mut b] {
        assert_ne!(s.bus_mut().read32(&(), E + 20).unwrap() & (1 << 22), 0);
        s.bus_mut().write32(&(), E + 20, 1 << 22).unwrap();
        assert_eq!(s.bus_mut().read32(&(), E + 20).unwrap(), 0);
        s.reset().unwrap();
        assert_eq!(s.bus_mut().read32(&(), T + 0x50).unwrap(), 0x1234);
        assert_eq!(s.bus_mut().read32(&(), R + 0x70).unwrap() & 0x8300, 0x8200);
    }
}

#[test]
fn shift_completes_on_the_next_async_divider_edge() {
    let mut b = Stm32f411Bus::new(None);
    for (addr, value) in [
        (R + 0x40, 1 << 28),
        (P, 256),
        (R + 0x70, 0x8101),
        (T + 36, 0xca),
        (T + 36, 0x53),
        (T + 8, 32),
        (T + 0x2c, 1 << 31),
        (T + 0x50, 42),
    ] {
        b.write32(&(), addr, value).unwrap();
    }
    b.set_now(Tick(62_499));
    assert_eq!(b.read32(&(), T + 12).unwrap() & 8, 8);
    b.set_now(Tick(62_500));
    assert_eq!(b.read32(&(), T + 12).unwrap() & 8, 0);
    assert_eq!(b.read32(&(), T).unwrap(), 1);
    b.rcc_mut().write(0x70, 1 << 16, u32::MAX);
    assert_eq!(b.read32(&(), T + 0x50).unwrap(), 0);
}

#[test]
fn tamper_two_is_bonded_only_on_f446_pa0() {
    use mimop_stm32f4::{f446::Stm32f446Bus, gpio::PortId};
    let mut a = Stm32f411Bus::new(None);
    let mut b = Stm32f446Bus::new(None);
    b.gpio_mut(PortId::A).set_external(0, Some(false));
    for (addr, value) in [
        (R + 0x40, 1 << 28),
        (P, 256),
        (R + 0x70, 0x8101),
        (T + 0x50, 42),
        (T + 0x40, 8),
    ] {
        a.write32(&(), addr, value).unwrap();
        b.write32(&(), addr, value).unwrap();
    }
    assert!(a.take_unsupported().unwrap().contains("TAMP2"));
    assert_eq!(b.take_unsupported(), None);
    b.gpio_mut(PortId::A).set_external(0, Some(true));
    assert_eq!(b.read32(&(), T + 0x50).unwrap(), 0);
}

#[test]
fn stop_resumes_at_wakeup_timer_edge() {
    let mut s = Stm32f446System::new(None);
    s.bus_mut()
        .load_flash(0, &[0, 0, 2, 32, 9, 0, 0, 8, 48, 191, 254, 231]);
    s.reset().unwrap();
    s.cpu_mut().primask = true;
    for (a, v) in [
        (0xe000ed10, 4),
        (0xe000e100, 8),
        (R + 0x40, 1 << 28),
        (P, 256),
        (R + 0x74, 1),
        (R + 0x70, 0x8200),
        (T + 36, 202),
        (T + 36, 83),
        (T + 20, 1),
        (E, 1 << 22),
        (E + 8, 1 << 22),
        (T + 8, 0x4403),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.run_until(Tick(1999));
    assert!(s.is_sleeping());
    let mut fork = s.fork().unwrap();
    s.run_until(Tick(2000));
    assert!(fork.step_one());
    for m in [&mut s, &mut fork] {
        assert!(!m.is_sleeping());
        assert_eq!(m.cpu_read32(E + 20), Ok(1 << 22));
        assert_eq!(m.cpu_read32(P + 4).unwrap() & 1, 1);
    }
}
