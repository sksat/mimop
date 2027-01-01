mod common;
use common::*;
use mimop::{state::SaveState, time::Tick};

// RM0433 §14. Each software request moves one word through the AXI port.
fn copy(b: &mut Bus, channel: u32, src: u32, dst: u32) {
    let c = 0x52000040 + channel * 64;
    w(b, R + 0xd4, 1);
    for (i, v) in [0x400c0aaa, 4, src, dst, 0, 0, 0].into_iter().enumerate() {
        w(b, c + 16 + i as u32 * 4, v);
    }
    w(b, c + 12, 0x10005);
    assert_eq!(r(b, c) & 2, 2);
}

// PM0253 §§2.2, 4.8, RM0433 §2.4. Bus-master traffic bypasses the M7.
#[test]
fn cache_visibility() {
    let mut s = program(&[0xe7fe]);
    s.bus_mut().enable_exact_cache();
    s.cpu_write32(0xe000ed14, 0x70200).unwrap();
    for (i, a) in [(0, 0x24000000), (3, 0x30000000)] {
        w(s.bus_mut(), a, 1);
        assert_eq!(s.cpu_read32(a).unwrap(), 1);
        s.cpu_write32(a, 2).unwrap();
        copy(s.bus_mut(), i, a, 0x24001000);
        assert_eq!(r(s.bus_mut(), 0x24001000), 1);
        s = s.fork().unwrap();
        s.cpu_write32(0xe000ef68, a).unwrap();
        copy(s.bus_mut(), i + 1, a, 0x24001000);
        assert_eq!(r(s.bus_mut(), 0x24001000), 2);
        w(s.bus_mut(), 0x24001000, 3);
        copy(s.bus_mut(), i + 2, 0x24001000, a);
        assert_eq!(s.cpu_read32(a).unwrap(), 2);
        s.cpu_write32(0xe000ef5c, a).unwrap();
        assert_eq!(s.cpu_read32(a).unwrap(), 3);
    }
    s.cpu_write32(0x20000000, 4).unwrap();
    assert_eq!(r(s.bus_mut(), 0x20000000), 4);
    // PMSAv7 normal non-cacheable AXI region.
    s.cpu_write32(0xe000ed9c, 0x24000000).unwrap();
    s.cpu_write32(0xe000eda0, 0x03080025).unwrap();
    s.cpu_write32(0xe000ed94, 5).unwrap();
    s.cpu_write32(0x24000000, 5).unwrap();
    assert_eq!(r(s.bus_mut(), 0x24000000), 5);
}

// PM0253 §4.8. I-cache entries survive a debugger edit until ICIMVAU.
#[test]
fn instruction_visibility() {
    let mut step = program(&[0x2001, 0xe7fd]);
    step.bus_mut().enable_exact_cache();
    step.cpu_write32(0xe000ed14, 0x60200).unwrap();
    assert!(step.step_one());
    step.bus_mut().load_flash(0x100, &0x2002u16.to_le_bytes());
    let mut run = step.fork().unwrap();
    let mut seed = 17u32;
    for _ in 0..8 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(step.current_tick().0 + 2 + u64::from(seed % 17));
        while step.current_tick() < end {
            assert!(step.step_one());
        }
        run.run_until(end);
    }
    assert!(step.save_state().unwrap() == run.save_state().unwrap());
    assert_eq!(step.cpu().reg.r[0], 1);
    step.cpu_write32(0xe000ef58, 0x08000100).unwrap();
    step.run_until(Tick(step.current_tick().0 + 4));
    assert_eq!(step.cpu().reg.r[0], 2);
}
