use essiun_stm32f411::{gpio::PortId, memory_map as m, system::Stm32f411System};

fn machine() -> Stm32f411System {
    let mut s = Stm32f411System::new(None);
    let mut image = [0xff; 0x80];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn register_masks_gate_and_reset() {
    let mut s = machine();
    for offset in [0, 4, 8, 12, 16, 20] {
        assert_eq!(s.cpu_read32(m::EXTI_BASE + offset).unwrap(), 0);
    }
    for offset in [0, 4, 8, 12, 16, 20] {
        s.cpu_write32(m::EXTI_BASE + offset, u32::MAX).unwrap();
        if offset != 20 {
            assert_eq!(s.cpu_read32(m::EXTI_BASE + offset).unwrap(), 0x7f_ffff);
        }
    }
    s.cpu_write32(m::SYSCFG_BASE + 8, u32::MAX).unwrap();
    assert_eq!(s.cpu_read32(m::SYSCFG_BASE + 8).unwrap(), 0);
    s.cpu_write32(m::RCC_BASE + 0x44, 1 << 14).unwrap();
    s.cpu_write32(m::SYSCFG_BASE + 8, u32::MAX).unwrap();
    assert_eq!(s.cpu_read32(m::SYSCFG_BASE + 8).unwrap(), 0xffff);
    s.cpu_write32(m::RCC_BASE + 0x24, 1 << 14).unwrap();
    s.cpu_write32(m::RCC_BASE + 0x24, 0).unwrap();
    assert_eq!(s.cpu_read32(m::SYSCFG_BASE + 8).unwrap(), 0);
}

#[test]
fn selected_pad_edges_latch_even_when_masked_and_clear_by_one() {
    let mut s = machine();
    s.cpu_write32(m::RCC_BASE + 0x30, 1 << 2).unwrap();
    s.cpu_write32(m::RCC_BASE + 0x44, 1 << 14).unwrap();
    s.cpu_write32(m::SYSCFG_BASE + 0x14, 2 << 4).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x0c, 1 << 13).unwrap();
    s.bus_mut().gpio_mut(PortId::C).set_external(13, Some(true));
    s.step_one();
    s.bus_mut()
        .gpio_mut(PortId::C)
        .set_external(13, Some(false));
    s.step_one();
    assert_eq!(
        s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & (1 << 13),
        1 << 13
    );
    assert_eq!(s.snapshot().scs.nvic_line[1] & (1 << 8), 0);
    s.cpu_write32(m::EXTI_BASE, 1 << 13).unwrap();
    s.step_one();
    assert_ne!(s.snapshot().scs.nvic_line[1] & (1 << 8), 0);
    s.cpu_write32(m::EXTI_BASE + 0x14, 1 << 13).unwrap();
    s.step_one();
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & (1 << 13), 0);
}

#[test]
fn software_lines_route_to_vector_groups() {
    let mut s = machine();
    s.cpu_write32(m::EXTI_BASE, 0x7f_ffff).unwrap();
    for (line, irq) in [
        (0, 6),
        (1, 7),
        (2, 8),
        (3, 9),
        (4, 10),
        (5, 23),
        (9, 23),
        (10, 40),
        (15, 40),
        (16, 1),
        (17, 41),
        (18, 42),
        (21, 2),
        (22, 3),
    ] {
        s.cpu_write32(m::EXTI_BASE + 0x10, 1 << line).unwrap();
        s.step_one();
        assert_ne!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
        s.cpu_write32(m::EXTI_BASE + 0x14, 1 << line).unwrap();
        s.step_one();
        assert_eq!(s.snapshot().scs.nvic_line[irq / 32] & (1 << (irq % 32)), 0);
    }
}

#[test]
fn exticr_reselection_rebases_without_an_edge_and_reset_resamples_held_pad() {
    let mut s = machine();
    s.cpu_write32(m::RCC_BASE + 0x30, 1 << 2).unwrap();
    s.cpu_write32(m::RCC_BASE + 0x44, 1 << 14).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x08, 1 << 13).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x0c, 1 << 13).unwrap();
    s.bus_mut().gpio_mut(PortId::C).set_external(13, Some(true));
    s.cpu_write32(m::SYSCFG_BASE + 0x14, 2 << 4).unwrap();
    s.step_one();
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap(), 0);
    s.bus_mut()
        .gpio_mut(PortId::C)
        .set_external(13, Some(false));
    s.step_one();
    assert_ne!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & (1 << 13), 0);
    s.reset().unwrap();
    s.cpu_write32(m::RCC_BASE + 0x44, 1 << 14).unwrap();
    s.cpu_write32(m::SYSCFG_BASE + 0x14, 2 << 4).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x0c, 1 << 13).unwrap();
    s.step_one();
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap(), 0);
}

#[test]
fn exticr_accepts_all_f411_port_codes() {
    for (code, port) in [
        (0, PortId::A),
        (1, PortId::B),
        (2, PortId::C),
        (3, PortId::D),
        (4, PortId::E),
        (7, PortId::H),
    ] {
        let mut s = machine();
        let gate = match port {
            PortId::H => 1 << 7,
            _ => 1 << code,
        };
        s.cpu_write32(m::RCC_BASE + 0x30, gate).unwrap();
        s.cpu_write32(m::RCC_BASE + 0x44, 1 << 14).unwrap();
        s.cpu_write32(m::SYSCFG_BASE + 8, code).unwrap();
        s.cpu_write32(m::EXTI_BASE + 8, 1).unwrap();
        s.step_one();
        s.bus_mut().gpio_mut(port).set_external(0, Some(true));
        s.step_one();
        assert_eq!(
            s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & 1,
            1,
            "port={port:?}"
        );
    }
}

#[test]
fn output_pad_edges_and_wfe_external_events() {
    let mut s = machine();
    s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    s.cpu_write32(m::RCC_BASE + 0x44, 1 << 14).unwrap();
    s.cpu_write32(m::GPIOA_BASE, 1).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x04, 1).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x08, 1).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x0c, 1).unwrap();
    s.bus_mut().load_flash(0x40, &0xbf20u16.to_le_bytes());
    s.bus_mut().load_flash(0x42, &0xbf00u16.to_le_bytes());
    s.bus_mut().load_flash(0x44, &0xe7feu16.to_le_bytes());
    s.cpu_mut().set_pc(0x0800_0040);
    s.step_one();
    assert!(s.is_sleeping());
    s.cpu_write32(m::GPIOA_BASE + 0x18, 1).unwrap();
    s.step_one();
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
    assert_ne!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & 1, 0);
    s.cpu_write32(m::EXTI_BASE + 0x14, 1).unwrap();
    s.cpu_write32(m::GPIOA_BASE + 0x18, 1 << 16).unwrap();
    s.step_one();
    assert_ne!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & 1, 0);
}

#[test]
fn fixed_tick_host_pad_changes_match_chunked_execution() {
    fn setup() -> Stm32f411System {
        let mut s = machine();
        s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
        s.cpu_write32(m::EXTI_BASE + 0x08, 1).unwrap();
        s.cpu_write32(m::EXTI_BASE + 0x0c, 1).unwrap();
        s
    }
    fn run(chunk: Option<u64>) -> essiun_stm32f411::snapshot::Stm32f411Snapshot {
        let mut s = setup();
        let mut seed = 0x1234_5678u32;
        for at in (5..105).step_by(5) {
            while s.current_tick().0 < at {
                if chunk == Some(0) {
                    s.step_one();
                } else {
                    s.run_until(essiun_core::time::Tick(
                        chunk.map_or(at, |n| (s.current_tick().0 + n).min(at)),
                    ));
                }
            }
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            s.bus_mut()
                .gpio_mut(PortId::A)
                .set_external(0, Some(seed & 1 != 0));
        }
        s.run_until(essiun_core::time::Tick(110));
        s.snapshot()
    }
    let reference = run(Some(0));
    for chunk in [Some(1), Some(7), Some(13), None] {
        assert_eq!(run(chunk), reference, "chunk={chunk:?}");
    }
}

#[test]
fn host_pad_change_between_run_until_calls_is_sampled() {
    let mut s = machine();
    s.cpu_write32(m::EXTI_BASE + 0x08, 1).unwrap();
    s.run_until(essiun_core::time::Tick(10));
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
    s.run_until(essiun_core::time::Tick(11));
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & 1, 1);
}

#[test]
fn firmware_bsrr_store_uses_live_output_input_path() {
    let mut s = machine();
    s.cpu_write32(m::RCC_BASE + 0x30, 1).unwrap();
    s.cpu_write32(m::GPIOA_BASE, 1).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x08, 1).unwrap();
    s.bus_mut().load_flash(0x40, &0x6008u16.to_le_bytes());
    s.cpu_mut().set_pc(0x0800_0040);
    s.cpu_mut().r[0] = 1;
    s.cpu_mut().r[1] = m::GPIOA_BASE + 0x18;
    s.step_one();
    assert_eq!(s.cpu_read32(m::GPIOA_BASE + 0x10).unwrap() & 1, 1);
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & 1, 1);
}

#[test]
fn swier_event_wakes_wfe_and_pr_clear_rearms_software_line() {
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0xbf20u16.to_le_bytes());
    s.bus_mut().load_flash(0x42, &0xbf00u16.to_le_bytes());
    s.cpu_mut().set_pc(0x0800_0040);
    s.cpu_write32(m::EXTI_BASE + 4, 1).unwrap();
    s.step_one();
    assert!(s.is_sleeping());
    s.cpu_write32(m::EXTI_BASE + 0x10, 1).unwrap();
    s.step_one();
    assert!(!s.is_sleeping());
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & 1, 0);
    s.cpu_write32(m::EXTI_BASE, 1).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x14, 1).unwrap();
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x10).unwrap() & 1, 0);
    s.cpu_write32(m::EXTI_BASE + 0x10, 1).unwrap();
    assert_eq!(s.cpu_read32(m::EXTI_BASE + 0x14).unwrap() & 1, 1);
}

#[test]
fn non_flash_memrmp_request_halts_visibly() {
    let mut s = machine();
    s.cpu_write32(m::RCC_BASE + 0x44, 1 << 14).unwrap();
    s.cpu_write32(m::SYSCFG_BASE, 2).unwrap();
    assert!(!s.step_one());
    assert!(s.halt_reason().unwrap().contains("SYSCFG MEMRMP"));
}

// EXTI drives NVIC by level: clearing ICPR while PR & IMR still hold the line
// must re-pend at the next boundary even though no EXTI register changed.
#[test]
fn held_exti_line_repends_after_icpr_clear() {
    let mut s = machine();
    s.cpu_write32(m::EXTI_BASE, 1).unwrap();
    s.cpu_write32(m::EXTI_BASE + 0x10, 1).unwrap();
    s.step_one();
    assert_ne!(s.snapshot().scs.nvic_pending[0] & (1 << 6), 0);
    s.cpu_write32(0xe000_e280, 1 << 6).unwrap();
    assert_eq!(s.snapshot().scs.nvic_pending[0] & (1 << 6), 0);
    s.step_one();
    assert_ne!(s.snapshot().scs.nvic_pending[0] & (1 << 6), 0);
}
