use super::host_input_contract_tests::test_bus;
use super::*;
use mimop::rtt_poller::RttMemory;

fn park_xip_for_test(sys: &mut Rp2350System) {
    sys.periph.qmi = Some(crate::qmi::Qmi::with_capacity(sys.bus.xip().size()));
    sys.bus
        .xip_mut()
        .load(0x1000_0010, &[0x12, 0x34, 0x56, 0x78]);
    sys.bus
        .xip_mut()
        .load(0x1000_1010, &[0x89, 0xab, 0xcd, 0xef]);
    sys.periph.qmi.as_mut().unwrap().write_mapped(
        &mut sys.bus,
        0x34,
        0x0400_0001,
        mimop::components::spi_nor::LineLevels::default(),
    );
    assert_eq!(
        sys.periph.qmi.as_ref().unwrap().read_path(),
        crate::qmi::ReadPath::Slow
    );
    assert_eq!(sys.bus.xip().size(), 0);
}

#[test]
fn fetch_window_does_not_expose_parked_flash() {
    use crate::cpu::fetch_window::{CachedFetchWindow, FetchPolicy};

    let mut sys = Rp2350System::new();
    park_xip_for_test(&mut sys);
    let mut effects = BusEffects::default();
    let bus = test_bus(&mut sys, &mut effects);
    let mut window = CachedFetchWindow::EMPTY;
    assert_eq!(window.code_bytes(&bus, &(), 0x1000_0010, 64), None);
}

#[test]
fn parked_xip_strict_reads_keep_plain_alignment_faults() {
    let mut plain = Rp2350System::new();
    let mut parked = Rp2350System::new();
    park_xip_for_test(&mut parked);
    for address in [0x1000_0011, 0x1400_0011, 0x1c00_0011] {
        let mut effects = BusEffects::default();
        let expected = test_bus(&mut plain, &mut effects)
            .read16(&(), address)
            .unwrap_err();
        let mut effects = BusEffects::default();
        assert_eq!(
            test_bus(&mut parked, &mut effects).read16(&(), address),
            Err(expected)
        );
    }
    for address in [0x1000_0012, 0x1400_0012, 0x1c00_0012] {
        let mut effects = BusEffects::default();
        let expected = test_bus(&mut plain, &mut effects)
            .read32(&(), address)
            .unwrap_err();
        let mut effects = BusEffects::default();
        assert_eq!(
            test_bus(&mut parked, &mut effects).read32(&(), address),
            Err(expected)
        );
    }
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut parked, &mut effects);
    assert_eq!(
        bus.read_exclusive(&(), 0x1400_0012, AccessWidth::Word),
        Err(BusError::Alignment {
            address: 0x1400_0012,
            width: AccessWidth::Word
        })
    );
    assert!(!bus.fetch_window(&(), 0x1000_0011).contains(0x1000_0011));
    assert_eq!(
        bus.fetch16(&(), 0x1000_0011),
        Err(BusError::Alignment {
            address: 0x1000_0011,
            width: AccessWidth::HalfWord
        })
    );
}

#[test]
fn parked_xip_misaligned_ldrh_and_ldr_match_plain_faults() {
    for (insn, address) in [(0x8808u16, 0x1000_0011), (0x6808, 0x1000_0012)] {
        let mut reasons = Vec::new();
        for slow in [false, true] {
            let mut sys = Rp2350System::new();
            if slow {
                park_xip_for_test(&mut sys);
            }
            sys.bus.sram_mut().load(0x2000_0000, &insn.to_le_bytes());
            let CpuCore::Arm(core) = &mut sys.core0 else {
                unreachable!()
            };
            core.reg.set_pc(0x2000_0000);
            core.reg.set_sp_main(0x2008_0000);
            core.reg.r[1] = address;
            sys.scs0.write(0xd14, 1 << 3);
            sys.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
            assert!(!sys.step_one());
            reasons.push(sys.halt_reason().unwrap().to_string());
        }
        assert_eq!(reasons[1], reasons[0], "{insn:#06x}");
        assert!(reasons[0].contains("Alignment"), "{}", reasons[0]);
    }
}

#[test]
fn parked_xip_dma_word_copy_reads_flash() {
    let mut sys = Rp2350System::new();
    sys.bus
        .sram_mut()
        .load(0x2000_0000, &0xe7feu16.to_le_bytes());
    let CpuCore::Arm(core) = &mut sys.core0 else {
        unreachable!()
    };
    core.reg.set_pc(0x2000_0000);
    park_xip_for_test(&mut sys);
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);
    bus.write32(&(), 0x5000_0000, 0x1000_0010).unwrap();
    bus.write32(&(), 0x5000_0004, 0x2000_4000).unwrap();
    bus.write32(&(), 0x5000_0008, 1).unwrap();
    bus.write32(
        &(),
        0x5000_000c,
        1 | (2 << 2) | (1 << 4) | (1 << 6) | (0x3f << 17),
    )
    .unwrap();
    for _ in 0..3 {
        assert!(sys.step_one(), "{:?}", sys.halt_reason());
    }
    assert_eq!(sys.bus.read32(&(), 0x2000_4000), Ok(0xefcd_ab89));
    let mut dbus = sys.make_dma_bus();
    assert_eq!(dbus.read32(0x1400_0010), Some(0xefcd_ab89));
    assert_eq!(dbus.read32(0x1c00_0010), Some(0x7856_3412));
}

#[test]
fn parked_xip_host_reads_flash() {
    let mut sys = Rp2350System::new();
    park_xip_for_test(&mut sys);
    let mut bytes = [0; 4];
    assert_eq!(sys.read_memory(0x1000_0010, &mut bytes), 4);
    assert_eq!(bytes, [0x89, 0xab, 0xcd, 0xef]);
    assert_eq!(
        sys.read_memory_u64(0x1000_0010, mimop::assert_dsl::MemWidth::U32),
        Some(0xefcd_ab89)
    );
    assert_eq!(sys.read_memory(0x1400_0010, &mut bytes), 4);
    assert_eq!(bytes, [0x89, 0xab, 0xcd, 0xef]);
    assert_eq!(sys.read_memory(0x1c00_0010, &mut bytes), 4);
    assert_eq!(bytes, [0x12, 0x34, 0x56, 0x78]);
}

/// RP2350 §4.4.1.3 permits execution from a pinned line outside both selects.
#[test]
fn pinned_code_matches_random_batch_boundaries() {
    fn make() -> Rp2350System {
        let mut sys = Rp2350System::new();
        let q = sys.periph.qmi.as_mut().unwrap();
        q.maintain(&mut sys.bus, 0x1bffc007);
        assert!(q.write_cache_ram(0x13ffc000, [1, 0x30, 0xfd, 0xe7]));
        let CpuCore::Arm(cpu) = &mut sys.core0 else {
            unreachable!()
        };
        cpu.reg.set_pc(0x13ffc000);
        cpu.reg.set_sp_main(0x20080000);
        sys
    }
    let mut fast = make();
    let mut slow = make();
    let mut seed = 13u32;
    for _ in 0..64 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(fast.current_tick.0 + 1 + u64::from(seed >> 25));
        fast.run_until(end);
        while slow.current_tick < end {
            assert!(slow.step_one());
        }
        assert!(!fast.is_halted(), "{:?}", fast.halt_reason());
        assert_eq!(fast.current_tick, slow.current_tick);
        let (CpuCore::Arm(a), CpuCore::Arm(b)) = (&fast.core0, &slow.core0) else {
            unreachable!()
        };
        assert_eq!(a.reg.r, b.reg.r);
        assert!(a.reg.r[0] > 0);
    }
}

/// RP2350 §4.4.1.3. A decoded block must stop before a pinned instruction.
#[test]
fn fetch_windows_clip_both_sides_of_pin() {
    use crate::cpu::fetch_window::{CachedFetchWindow, FetchPolicy};
    let mut sys = Rp2350System::new();
    sys.periph
        .qmi
        .as_mut()
        .unwrap()
        .maintain(&mut sys.bus, 0x18000017);
    let mut effects = BusEffects::default();
    let bus = test_bus(&mut sys, &mut effects);
    let mut window = CachedFetchWindow::EMPTY;
    assert_eq!(
        window.code_bytes(&bus, &(), 0x1000000c, 64).unwrap().len(),
        4
    );
    assert_eq!(window.code_bytes(&bus, &(), 0x10000010, 64), None);
    assert_eq!(
        window.code_bytes(&bus, &(), 0x10000018, 64).unwrap().len(),
        64
    );
    assert_eq!(window.code_bytes(&bus, &(), 0x10000016, 64), None);
}

/// RP2350 §§4.4, 10.6. FORCE_CORE_NS and ACCESSCTRL apply to plain flash too.
#[test]
fn arm_xip_permissions_close_existing_mapping() {
    let mut sys = Rp2350System::new();
    let mut effects = BusEffects::default();
    let mut bus = test_bus(&mut sys, &mut effects);
    bus.local.arm_privileged = Some(true);
    bus.write32(&(), 0x40060018, 0xacce00ef).unwrap();
    assert!(bus.read32(&(), 0x10000000).is_err());
    assert!(!bus.fetch_window(&(), 0x10000000).contains(0x10000000));
    bus.write32(&(), 0x40060018, 0xacce00ff).unwrap();
    bus.write32(&(), 0x40060004, 0xacce0002).unwrap();
    bus.local.core_id = 1;
    assert!(bus.read32(&(), 0x14000000).is_ok());
    assert!(bus.read32(&(), 0x1c000000).is_err());
    assert!(bus.write8(&(), 0x18000007, 0).is_err());
    assert!(
        bus.probe(&(), 0x18000007, AccessWidth::Byte, BusAccessKind::Write)
            .is_err()
    );
    assert!(
        bus.probe(&(), 0x1c000000, AccessWidth::Word, BusAccessKind::Read)
            .is_err()
    );
    assert!(bus.read32(&(), 0x400c8000).is_err());
    assert!(bus.read32(&(), crate::qmi::BASE).is_err());
}

/// RP2350 §§4.4.1, 12.14. M0 reset format takes 96 clocks at divider four.
#[test]
fn exact_flash_batch_boundaries() {
    fn make() -> Rp2350System {
        let mut s = Rp2350System::new();
        s.bus.xip_mut().load(0x10000000, &[1, 0x30, 0xfd, 0xe7]);
        let CpuCore::Arm(cpu) = &mut s.core0 else {
            unreachable!()
        };
        cpu.reg.set_pc(0x10000000);
        cpu.reg.set_sp_main(0x20080000);
        s.configure_xip_cache(true, false);
        s
    }
    let mut slow = make();
    let mut fast = make();
    let mut seed = 19u32;
    for _ in 0..48 {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let end = Tick(fast.current_tick.0 + 1 + u64::from(seed >> 27));
        fast.run_until(end);
        while slow.current_tick < end {
            assert!(slow.step_one());
        }
        assert_eq!(fast.current_tick, slow.current_tick);
        let (CpuCore::Arm(a), CpuCore::Arm(b)) = (&fast.core0, &slow.core0) else {
            unreachable!()
        };
        assert_eq!(a.reg.r, b.reg.r);
        let hits = fast
            .periph
            .qmi
            .as_mut()
            .unwrap()
            .read_xip_ctrl_mapped(&mut fast.bus, 12);
        let acc = fast
            .periph
            .qmi
            .as_mut()
            .unwrap()
            .read_xip_ctrl_mapped(&mut fast.bus, 16);
        assert_eq!(hits + 1, acc);
        if end.0 <= 384 {
            assert_eq!(acc, 1);
        }
    }
}
