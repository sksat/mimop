use mimop::{state::SaveState, time::Tick};
use mimop_stm32g071::{gpio::PortId, system::Stm32g071System as System};
const T: u32 = 0x40002800;
const B: u32 = 0x4000b000;
const R: u32 = 0x40021000;
fn setup() -> System {
    let mut s = System::new(None);
    s.bus_mut().load_flash(0, &[0xfe, 0xe7]);
    s.cpu_mut().pc = 0x08000000;
    for (a, v) in [
        (R + 0x3c, 1 << 28 | 1024),
        (0x40007000, 0x300),
        (R + 0x60, 1),
        (R + 0x5c, 0x8200),
        (T + 36, 202),
        (T + 36, 83),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s
}
#[test]
fn direct_wakeup_and_scr() {
    let mut s = setup();
    s.cpu_write32(T + 20, 1).unwrap();
    s.cpu_write32(T + 24, 0x4403).unwrap();
    s.run_until(Tick(1001));
    let mut b = System::new(None);
    b.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(2001));
    for _ in 0..1000 {
        assert!(b.step_one());
    }
    for m in [&mut b, &mut s] {
        assert_eq!(m.cpu_read32(T + 0x54), Ok(4));
        assert_ne!(m.cpu_read32(0xe000e200).unwrap() & 4, 0);
        m.cpu_write32(T + 0x5c, 4).unwrap();
        assert_eq!(m.cpu_read32(T + 0x50), Ok(0));
    }
}
#[test]
fn tamp_erase_clear_and_noerase() {
    let mut s = setup();
    s.bus_mut().set_external(PortId::C, 13, Some(false));
    s.cpu_write32(B + 0x2c, 1).unwrap();
    s.cpu_write32(B, 1).unwrap();
    for noerase in 0..=1 {
        s.cpu_write32(B + 4, noerase).unwrap();
        s.cpu_write32(B + 0x110, 55).unwrap();
        assert_eq!(s.cpu_read32(B + 0x110), Ok(55));
        s.bus_mut().set_external(PortId::C, 13, Some(true));
        assert_eq!(s.cpu_read32(B + 0x34), Ok(1));
        assert_eq!(s.cpu_read32(B + 0x110), Ok(55 * noerase));
        s.cpu_write32(B + 0x3c, 1).unwrap();
        s.bus_mut().set_external(PortId::C, 13, Some(false));
    }
}

#[test]
fn leniency_does_not_swallow_unsupported_tamper_sources() {
    let mut s = setup();
    s.set_mmio_policy(mimop::board::MmioPolicy::Lenient);
    s.cpu_write32(B, 1 << 16).unwrap();
    s.step_one();
    assert!(s.halt_reason().unwrap().contains("TAMP"));
}
