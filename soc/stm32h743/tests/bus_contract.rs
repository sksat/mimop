use mimop_cortex_m::mainline::elf::ElfTarget;
mod common;
use common::*;
use mimop_cortex_m::mainline::bus::{PollBus, V7mBus};
#[test]
fn separate_windows() {
    let mut b = bus();
    assert_eq!(Bus::BOOT_VECTOR_BASE, 0x08000000);
    b.load_segment(0x08000000, 0x08000002, &[1, 2]).unwrap();
    assert!(b.load_segment(0x08100000, 0x08100004, &[1]).is_err());
    for (a, k) in [
        (0, 64),
        (0x20000000, 128),
        (0x24000000, 512),
        (0x30000000, 288),
        (0x38000000, 64),
        (0x38800000, 4),
    ] {
        let end = a + k * 1024;
        assert_eq!(r(&mut b, a), 0);
        assert!(Bus::ordinary_memory(end - 1));
        assert!(Bus::normal_memory(a + 1, 4));
        assert!(!Bus::normal_memory(end - 1, 2));
        w(&mut b, end - 4, u32::MAX);
        b.load_segment(end - 4, end, &[3, 4]).unwrap();
        assert_eq!(b.fetch16_fast(&(), end - 4), Some(1027));
        assert_eq!(b.peek(end - 4, 4), Some(1027));
        assert!(b.load_segment(end - 1, end + 1, &[1]).is_err());
    }
    w(&mut b, 0, 42);
    assert_eq!(b.peek(0x08000000, 2), Some(513));
    w(&mut b, 0x081ffffc, 1);
    assert_eq!(r(&mut b, F + 0x110), 1 << 18);
}
#[test]
fn alignment_and_holes() {
    let mut b = bus();
    for a in [
        0x22000000, 0x42000000, 0x1ff00000, 0x1ff0f000, 0x08200000, 0x10000,
    ] {
        assert!(!Bus::ordinary_memory(a));
        assert!(b.read32(&(), a).is_err());
    }
    assert!(b.read32(&(), 1).is_err());
    assert!(!Bus::normal_memory(R + 1, 2));
    assert!(b.write16(&(), R + 1, 0).is_err());
}

#[test]
fn m7_cpu_view() {
    use mimop_core::bus::{AccessWidth::Word, BusAccessKind::Read};
    use mimop_cortex_m::mainline::{cpu_bus::CpuBus, scs::Scs};
    let mut b = bus();
    let mut scs = Scs::new();
    let mut cpu = CpuBus::new(&mut b, &mut scs, true);
    for a in [1, 0x08000001, 0x24000001, 0x30020001, 0x38800001] {
        cpu.probe_unaligned(&(), a, Word, Read).unwrap()
    }
    for a in [0x30047fff, R + 1, 0x22000000, 0x42000000] {
        assert!(cpu.probe_unaligned(&(), a, Word, Read).is_err())
    }
    cpu.write32(&(), 0, 42).unwrap();
    assert!(!cpu.needs_boundary);
    cpu.write32(&(), 0x08000000, 0).unwrap();
    assert!(cpu.needs_boundary);
    assert_eq!(r(cpu.bus, F + 16), 1 << 18);
}

#[test]
fn unaligned_ldr_across_d2_banks() {
    for boundary in [0x3002_0000, 0x3004_0000] {
        let mut s = program(&[0x6808, 0xe7fe]);
        s.cpu_write32(boundary - 4, 0x44332211).unwrap();
        s.cpu_write32(boundary, 0x88776655).unwrap();
        s.cpu_mut().r[1] = boundary - 2;
        assert!(s.step_one());
        assert_eq!(s.cpu().r[0], 0x66554433);
    }
}

#[test]
fn final_flash_halfword_and_wide_fetch_match_stepping() {
    for offset in [0x1ffffa, 0x1ffffe] {
        let mut s = program(&[0xe7fe]);
        s.bus_mut()
            .load_flash(0x1ffffa, &[0x40, 0xf2, 0x34, 0x10, 0xfe, 0xe7]);
        s.cpu_mut().r[15] = 0x08000000 + offset;
        let mut stepped = s.fork().unwrap();
        for _ in 0..20 {
            assert!(stepped.step_one());
        }
        s.run_until(mimop_core::time::Tick(20));
        assert_eq!(s.snapshot(), stepped.snapshot());
    }
}
