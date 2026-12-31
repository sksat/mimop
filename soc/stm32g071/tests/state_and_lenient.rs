use mimop::{lenient_mmio::MmioPolicy, state::SaveState, time::Tick};
use mimop_stm32g071::system::Stm32g071System;

#[test]
fn state_round_trip_at_reset() {
    let source = Stm32g071System::new(None);
    let bytes = source.save_state().unwrap();
    let mut target = Stm32g071System::new(None);
    target.restore_state(&bytes).unwrap();
    let a = source.snapshot();
    let b = target.snapshot();
    assert_eq!(a.cpu, b.cpu);
    assert_eq!(a.scs, b.scs);
    assert_eq!(a.adc, b.adc);
    if a.bus_state != b.bus_state {
        let i = a
            .bus_state
            .bytes()
            .zip(b.bus_state.bytes())
            .position(|(x, y)| x != y)
            .unwrap();
        panic!(
            "bus state at {i}: {:?} vs {:?}",
            &a.bus_state[i..i + 80],
            &b.bus_state[i..i + 80]
        );
    }
    assert_eq!(a.tick, b.tick);
}

#[test]
fn lenient_unimplemented_and_unmapped_are_distinct() {
    let mut system = Stm32g071System::new(None);
    system.set_mmio_policy(MmioPolicy::Lenient);
    assert_eq!(system.cpu_read32(0x4000_a000).unwrap(), 0);
    assert_eq!(system.cpu_read32(0x4000_3008).unwrap(), 0x0fff);
    system.cpu_write32(0x4000_a000, 0x1234_5678).unwrap();
    assert_eq!(system.cpu_read32(0x4000_a000).unwrap(), 0x1234_5678);
    assert!(system.cpu_read32(0x4002_0400).is_err());
    assert!(Stm32g071System::new(None).cpu_read32(0x4002_0400).is_err());
    assert!(system.lenient_mmio_warnings().is_empty());
    let mut flash = [0xff; 0x80];
    flash[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0x6808u16.to_le_bytes()); // LDR r0,[r1]
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system.cpu_mut().r[1] = 0x4000_a000;
    system.step_one();
    assert_eq!(system.cpu().r[0], 0x1234_5678);
    assert_eq!(system.lenient_mmio_warnings().len(), 1);
    assert!(system.lenient_mmio_warnings()[0].contains("UCPD1"));
    let state = system.save_state().unwrap();
    let mut restored = Stm32g071System::new(None);
    restored.restore_state(&state).unwrap();
    assert_eq!(
        restored.lenient_mmio_warnings(),
        system.lenient_mmio_warnings()
    );
}

fn loop_machine() -> Stm32g071System {
    let mut system = Stm32g071System::new(None);
    let mut flash = [0xff; 0x80];
    flash[..4].copy_from_slice(&0x2000_9000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[0x40..0x42].copy_from_slice(&0x3001u16.to_le_bytes()); // ADDS r0,#1
    flash[0x42..0x44].copy_from_slice(&0xe7fdu16.to_le_bytes()); // B .-2
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system
}

#[test]
fn continuation_and_cached_flash_fault() {
    for split in [0, 1, 2, 7, 31, 100] {
        let mut reference = loop_machine();
        reference.run_until(Tick(split));
        let state = reference.save_state().unwrap();
        let mut resumed = Stm32g071System::new(None);
        resumed.restore_state(&state).unwrap();
        assert_eq!(resumed.save_state().unwrap(), state);
        reference.run_until(Tick(200));
        resumed.run_until(Tick(200));
        let a = reference.snapshot();
        let b = resumed.snapshot();
        assert_eq!(a.cpu, b.cpu, "cpu split {split}");
        assert_eq!(a.tick, b.tick, "tick split {split}");
        assert_eq!(a.scs, b.scs, "scs split {split}");
        assert_eq!(a.bus_state, b.bus_state, "bus split {split}");
    }
    let mut system = loop_machine();
    system.run_until(Tick(10));
    let before = system.cpu().r[0];
    system.inject_flash_xor(0x0800_0040, 1).unwrap(); // ADDS r0,#1 -> ADDS r0,#0
    system.run_until(Tick(20));
    assert_eq!(system.cpu().r[0], before);
}

// RM0444 §33.4 Tables 183–184, RCC_APBENR1 and Table 59.
#[test]
fn basic_usarts_share_irq_and_lack_full_extensions() {
    use mimop_stm32g071::{
        dma_map::usart_request,
        memory_map::*,
        usart::{bit::*, reg::*},
    };
    let mut s = Stm32g071System::new(None);
    s.cpu_write32(RCC_BASE + 0x3c, 3 << 18).unwrap();
    for (i, base) in [USART3_BASE, USART4_BASE].into_iter().enumerate() {
        s.cpu_write32(base + CR2, CR2_LINEN | CR2_CLKEN).unwrap();
        assert_eq!(s.cpu_read32(base + CR2).unwrap(), CR2_CLKEN);
        s.cpu_write32(base + CR1, CR1_UE | CR1_TE | CR1_TXEIE)
            .unwrap();
        assert!(s.bus().irq_lines()[2]);
        assert_eq!(usart_request(54 + i as u8 * 2), Some((3 + i, false)));
    }
}
