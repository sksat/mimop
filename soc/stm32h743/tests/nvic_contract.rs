mod common;
#[test]
fn last_word_and_unimplemented_lanes() {
    let mut s = common::program(&[0xe7fe]);
    assert_eq!(s.cpu_read32(0xe000_e004), Ok(4));
    s.cpu_write32(0xe000_e110, 0xffe00000).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e110), Ok(1 << 21));
    s.cpu_write32(0xe000_e494, 0xffffff00).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e494), Ok(0xf000));
    s.cpu_write32(0xe000_e190, !0).unwrap();
    assert_eq!(s.cpu_read32(0xe000_e110), Ok(0));
    assert_eq!(s.snapshot().scs.nvic_priority.len(), 150);
}

#[test]
fn wakeup_vector_is_deliverable_but_padding_is_inert() {
    let mut s = common::program(&[0xe7fe]);
    s.bus_mut()
        .load_flash(165 * 4, &0x08000201u32.to_le_bytes());
    s.cpu_write32(0xe000e110, !0).unwrap();
    s.cpu_write32(0xe000e210, 0xffe00000).unwrap();
    assert_eq!(s.cpu_read32(0xe000e210), Ok(1 << 21));
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 165);
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 0);
}

#[test]
fn cryp_software_interrupt_is_part_specific() {
    use essiun_stm32h743::{Part, system::Stm32h743System};
    for (part, mask) in [(Part::H743, 0), (Part::H753, 1 << 15)] {
        let mut s = Stm32h743System::with_part(part, None);
        for (set, clear) in [(0xe000e108, 0xe000e188), (0xe000e208, 0xe000e288)] {
            s.cpu_write32(set, 1 << 15).unwrap();
            assert_eq!(s.cpu_read32(set), Ok(mask));
            s.cpu_write32(clear, 1 << 15).unwrap();
            assert_eq!(s.cpu_read32(set), Ok(0));
        }
        s.cpu_write32(0xe000e44c, 0xff000000).unwrap();
        assert_eq!(
            s.cpu_read32(0xe000e44c),
            Ok(if mask == 0 { 0 } else { 0xf0000000 })
        );
        s.cpu_write32(0xe000ef00, 79).unwrap();
        assert_eq!(s.cpu_read32(0xe000e208), Ok(mask));
    }
}

#[test]
fn h753_pending_cryp_survives_restore_and_exception_return() {
    use essiun_core::state::SaveState;
    use essiun_stm32h743::{Part, system::Stm32h743System};
    let mut s = common::program_on(Stm32h743System::with_part(Part::H753, None), &[0xe7fe]);
    s.bus_mut().load_flash(95 * 4, &0x08000201u32.to_le_bytes());
    s.cpu_write32(0xe000e108, 1 << 15).unwrap();
    s.cpu_write32(0xe000ef00, 79).unwrap();
    let bytes = s.save_state().unwrap();
    s.reset().unwrap();
    s.restore_state(&bytes).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 95);
    assert!(s.scs().nvic.is_active(79));
    assert!(s.step_one());
    assert_eq!(s.cpu().exception_number, 0);
    assert!(!s.scs().nvic.is_pending(79));
}

#[test]
fn cryp_priority_lane_probe_is_side_effect_free() {
    use essiun_core::bus::{AccessWidth, BusAccessKind, BusAccessor};
    use essiun_stm32h743::{Part, cpu_bus::CpuBus, system::Stm32h743System};
    for (part, expected) in [(Part::H743, 0), (Part::H753, 0xa0)] {
        let mut s = Stm32h743System::with_part(part, None);
        let mut scs = s.scs().clone();
        let mut cpu = CpuBus::new(s.bus_mut(), &mut scs, true);
        let lane = 0xe000_e44f;
        cpu.probe(&(), lane, AccessWidth::Byte, BusAccessKind::Write)
            .unwrap();
        assert_eq!(cpu.read8(&(), lane), Ok(0));
        cpu.write8(&(), lane, 0xaf).unwrap();
        assert_eq!(cpu.read8(&(), lane), Ok(expected));
    }
}
