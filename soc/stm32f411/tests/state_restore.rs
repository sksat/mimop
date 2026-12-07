use essiun_core::{
    bus::BusAccessor,
    state::{SaveState, StateError},
    time::Tick,
};
use essiun_stm32f411::{memory_map as m, system::Stm32f411System};
use proptest::prelude::*;

fn machine(program: &[u16]) -> Stm32f411System {
    let mut system = Stm32f411System::new(None);
    let mut flash = [0xff; 0x100];
    flash[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    flash[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    flash[15 * 4..15 * 4 + 4].copy_from_slice(&0x0800_0081u32.to_le_bytes());
    for (i, word) in program.iter().enumerate() {
        flash[0x40 + i * 2..0x42 + i * 2].copy_from_slice(&word.to_le_bytes());
    }
    flash[0x80..0x82].copy_from_slice(&0x4770u16.to_le_bytes());
    system.bus_mut().load_flash(0, &flash);
    system.reset().unwrap();
    system
}

fn poll_tim() -> Stm32f411System {
    let mut system = machine(&[0x6808, 0xe7fd]); // LDR r0,[r1]; B back
    system.cpu_mut().r[1] = m::TIM2_BASE + 0x24;
    system
        .bus_mut()
        .write32(&(), m::RCC_BASE + 0x40, 1)
        .unwrap();
    system
        .bus_mut()
        .write32(&(), m::TIM2_BASE + 0x2c, 31)
        .unwrap();
    system.bus_mut().write32(&(), m::TIM2_BASE, 1).unwrap();
    system
}

fn wfi_systick() -> Stm32f411System {
    let mut system = machine(&[0xbf30, 0x2001, 0xe7fe]);
    system.cpu_write32(0xe000_e014, 7).unwrap();
    system.cpu_write32(0xe000_e010, 7).unwrap();
    system.cpu_mut().s[0] = 0x7fc0_1234; // NaN payload is saved as bits.
    system.cpu_mut().fpscr = 0x8000_0000;
    system
}

#[test]
fn hse_clock_selection_after_restore() {
    let mut reference = Stm32f411System::new(Some(8_000_000));
    let bytes = reference.save_state().unwrap();
    let mut restored = Stm32f411System::new(None);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(restored.save_state().unwrap(), bytes);
    let mut default = Stm32f411System::new(None);
    for system in [&mut reference, &mut restored, &mut default] {
        system.bus_mut().write32(&(), m::RCC_BASE, 1 << 16).unwrap();
        system.bus_mut().write32(&(), m::RCC_BASE + 8, 1).unwrap();
    }
    assert_eq!(reference.bus().rcc().clocks().sysclk_hz, 8_000_000);
    assert_eq!(restored.bus().rcc().clocks().sysclk_hz, 8_000_000);
    assert_ne!(default.bus().rcc().clocks().sysclk_hz, 8_000_000);
    assert_eq!(
        reference.save_state().unwrap(),
        restored.save_state().unwrap()
    );
}

fn advance(system: &mut Stm32f411System, tick: u64, steps: bool) {
    if steps {
        while system.current_tick().0 < tick && !system.is_halted() {
            system.step_one();
        }
    } else {
        system.run_until(Tick(tick));
    }
}

fn continuation(make: fn() -> Stm32f411System, split: u64, end: u64, steps: bool) {
    let mut reference = make();
    let mut candidate = make();
    advance(&mut reference, split, steps);
    advance(&mut candidate, split, steps);
    let bytes = candidate.save_state().unwrap();
    if split == 0 {
        println!("STM32F411 saved bytes: {}", bytes.len());
    }
    let mut restored = Stm32f411System::new(None);
    restored.restore_state(&bytes).unwrap();
    assert_eq!(
        restored.save_state().unwrap(),
        bytes,
        "canonical at {split}"
    );
    advance(&mut reference, end, steps);
    advance(&mut restored, end, !steps);
    assert_eq!(reference.current_tick(), restored.current_tick());
    assert_eq!(reference.is_halted(), restored.is_halted());
    assert_eq!(reference.cpu(), restored.cpu());
    let a = reference.save_state().unwrap();
    let b = restored.save_state().unwrap();
    assert_eq!(
        a.iter().zip(&b).position(|(x, y)| x != y),
        None,
        "split {split}; lengths {} {}",
        a.len(),
        b.len()
    );
}

#[test]
fn timer_sleep_systick_fpu_and_fork() {
    for split in [0, 1, 7, 31, 32, 33, 101] {
        continuation(poll_tim, split, 200, split % 2 == 0);
    }
    for split in [0, 1, 6, 7, 8, 20] {
        continuation(wfi_systick, split, 50, split % 2 == 0);
    }
    let original = wfi_systick();
    let mut fork = original.fork().unwrap();
    assert_eq!(fork.save_state().unwrap(), original.save_state().unwrap());
    fork.step_one();
    assert_ne!(fork.save_state().unwrap(), original.save_state().unwrap());
}

#[test]
fn failed_restore_is_atomic() {
    let source = poll_tim().save_state().unwrap();
    let mut target = wfi_systick();
    let before = target.save_state().unwrap();
    let mut bad = source.clone();
    bad[20] ^= 1;
    let wrong_id = essiun_core::state::encode_state(
        essiun_core::state::StateMeta {
            id: "other",
            variant: &[],
            schema_version: 1,
            firmware_fingerprint: None,
        },
        &0u8,
    )
    .unwrap();
    let wrong_schema = essiun_core::state::encode_state(
        essiun_core::state::StateMeta {
            id: "essiun-stm32f411",
            variant: &[],
            schema_version: 3,
            firmware_fingerprint: None,
        },
        &0u8,
    )
    .unwrap();
    for bytes in [
        &bad[..],
        &source[..source.len() - 1],
        &wrong_id,
        &wrong_schema,
    ] {
        assert!(target.restore_state(bytes).is_err());
        assert_eq!(target.save_state().unwrap(), before);
    }
    assert!(matches!(
        target.restore_state(&wrong_id),
        Err(StateError::IdMismatch { .. })
    ));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 16, .. ProptestConfig::default() })]
    #[test]
    fn random_restore_points(points in prop::collection::vec(0u64..100, 0..4)) {
        let mut reference = poll_tim();
        let mut candidate = poll_tim();
        for split in points {
            let end = split.max(candidate.current_tick().0);
            advance(&mut reference, end, false);
            advance(&mut candidate, end, false);
            let bytes = candidate.save_state().unwrap();
            let mut fresh = Stm32f411System::new(None);
            fresh.restore_state(&bytes).unwrap();
            candidate = fresh;
        }
        advance(&mut reference, 150, true);
        advance(&mut candidate, 150, false);
        prop_assert_eq!(reference.save_state().unwrap(), candidate.save_state().unwrap());
    }
}

fn dma_usart_mid_frame() -> Stm32f411System {
    let mut system = machine(&[0xe7fe]);
    let bus = system.bus_mut();
    bus.write32(&(), m::RCC_BASE + 0x30, (1 << 21) | 1).unwrap();
    bus.write32(&(), m::RCC_BASE + 0x40, 1 << 17).unwrap();
    bus.write32(&(), m::GPIOA_BASE, 0xa800_0020).unwrap();
    bus.write32(&(), m::GPIOA_BASE + 0x20, 7 << 8).unwrap();
    bus.write32(&(), m::USART2_BASE + 8, 10).unwrap();
    bus.write32(&(), m::USART2_BASE + 12, 0x2008).unwrap();
    bus.write32(&(), m::USART2_BASE + 20, 1 << 7).unwrap();
    for (index, byte) in b"ABC".iter().enumerate() {
        bus.write8(&(), m::SRAM_BASE + index as u32, *byte).unwrap();
    }
    let stream = m::DMA1_BASE + 0x10 + 6 * 0x18;
    bus.write32(&(), stream + 4, 3).unwrap();
    bus.write32(&(), stream + 8, m::USART2_BASE + 4).unwrap();
    bus.write32(&(), stream + 12, m::SRAM_BASE).unwrap();
    bus.write32(&(), stream, 4 << 25 | 1 << 6 | 1 << 10 | 1)
        .unwrap();
    system
}

fn tim9_irq_pending() -> Stm32f411System {
    let mut system = machine(&[0xbf30, 0x2001, 0xe7fe]);
    system
        .bus_mut()
        .load_flash((16 + 24) * 4, &0x0800_0101u32.to_le_bytes());
    system.bus_mut().load_flash(0x100, &0x4770u16.to_le_bytes());
    let timer = 0x4001_4000;
    system.cpu_write32(0x4002_3844, 1 << 16).unwrap();
    system.cpu_write32(timer + 0x2c, 7).unwrap();
    system.cpu_write32(timer + 0x14, 1).unwrap();
    system.cpu_write32(timer + 0x10, 0).unwrap();
    system.cpu_write32(timer + 0x0c, 1).unwrap();
    system.cpu_write32(timer, 1).unwrap();
    system.cpu_write32(0xe000_e100, 1 << 24).unwrap();
    system
}

#[test]
fn tim_interrupt_pending_and_wfi_wakeup_continue() {
    for split in [0, 1, 6, 7, 8, 9, 20] {
        continuation(tim9_irq_pending, split, 50, split % 2 == 0);
    }
}

#[test]
fn dma_and_usart_mid_frame_continue() {
    for split in [0, 1, 50, 99, 100, 150, 199, 200] {
        continuation(dma_usart_mid_frame, split, 350, split % 2 == 0);
    }
}

#[test]
fn assembled_m4_firmware_continues_when_available() {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/../../board/nucleo-f411re");
    let Some(bytes) = essiun_testkit::firmware::build_m4_asm(directory, "hello") else {
        essiun_testkit::toolchain::require_toolchain_or_skip("Cortex-M4 toolchain unavailable");
        return;
    };
    for split in [1, 37, 1000] {
        let make = || {
            let mut system = Stm32f411System::new(None);
            system.load_elf(&bytes).unwrap();
            system
        };
        let mut reference = make();
        let mut candidate = make();
        reference.run_until(Tick(split));
        candidate.run_until(Tick(split));
        let bytes = candidate.save_state().unwrap();
        let mut restored = Stm32f411System::new(None);
        restored.restore_state(&bytes).unwrap();
        advance(&mut reference, 2_000, true);
        advance(&mut restored, 2_000, false);
        assert_eq!(reference.cpu(), restored.cpu());
        assert_eq!(
            reference.save_state().unwrap(),
            restored.save_state().unwrap()
        );
    }
}
