use mimop::time::Tick;
use mimop_stm32f103::gpio::PortId;
use mimop_stm32f103::system::Stm32f103System;

fn machine(program: &[u16]) -> Stm32f103System {
    let mut s = Stm32f103System::new(None);
    let mut image = [0xff; 0x120];
    image[..4].copy_from_slice(&0x2000_5000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[15 * 4..15 * 4 + 4].copy_from_slice(&0x0800_0081u32.to_le_bytes());
    image[(16 + 38) * 4..(16 + 38) * 4 + 4].copy_from_slice(&0x0800_00a1u32.to_le_bytes());
    for (i, insn) in program.iter().enumerate() {
        image[0x40 + i * 2..0x42 + i * 2].copy_from_slice(&insn.to_le_bytes());
    }
    image[0x80..0x82].copy_from_slice(&0x2205u16.to_le_bytes());
    image[0x82..0x84].copy_from_slice(&0x4770u16.to_le_bytes());
    image[0xa0..0xa2].copy_from_slice(&0x4770u16.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn wfi_systick_fast_forward_matches_steps() {
    let setup = || {
        let mut s = machine(&[0xbf30, 0x2001, 0xe7fe]);
        s.cpu_write32(0xe000_e014, 7).unwrap();
        s.cpu_write32(0xe000_e010, 7).unwrap();
        s
    };
    let mut stepped = setup();
    for _ in 0..20 {
        assert!(stepped.step_one());
    }
    assert!(stepped.executed_instructions() < 15);
    for chunk in [1, 2, 7, 100] {
        let mut s = setup();
        while s.current_tick() < Tick(20) {
            s.run_until(Tick((s.current_tick().0 + chunk).min(20)));
        }
        assert_eq!(s.snapshot(), stepped.snapshot(), "chunk={chunk}");
    }
}

#[test]
fn wfi_primask_wakes_without_taking_and_basepri_holds_sleep() {
    let mut masked = machine(&[0xbf30, 0x2001, 0xe7fe]);
    masked.cpu_mut().primask = true;
    masked.cpu_write32(0xe000_e014, 3).unwrap();
    masked.cpu_write32(0xe000_e010, 7).unwrap();
    assert!(masked.step_one());
    masked.run_until(Tick(5));
    assert!(!masked.is_sleeping());
    assert_eq!(masked.snapshot().scs.icsr & 0x1ff, 0);
    masked.cpu_mut().primask = false;
    assert!(masked.step_one());
    assert_eq!(masked.snapshot().scs.icsr & 0x1ff, 15);

    let mut basepri = machine(&[0xbf30, 0x2001, 0xe7fe]);
    basepri.cpu_mut().basepri = 0x80;
    basepri.cpu_write32(0xe000_ed20, 0x8000_0000).unwrap();
    basepri.cpu_write32(0xe000_e014, 3).unwrap();
    basepri.cpu_write32(0xe000_e010, 7).unwrap();
    assert!(basepri.step_one());
    basepri.run_until(Tick(50));
    assert!(basepri.is_sleeping());
    assert_eq!(basepri.executed_instructions(), 1);
}

#[test]
fn wfe_sev_and_sevonpend_disabled_irq() {
    let mut s = machine(&[0xbf40, 0xbf20, 0xbf20, 0x2001]);
    assert!(s.step_one());
    assert!(s.snapshot().event_register);
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(!s.snapshot().event_register);
    assert!(s.step_one());
    assert!(s.is_sleeping());
    s.cpu_write32(0xe000_ed10, 1 << 4).unwrap();
    s.cpu_write32(0xe000_e204, 1 << 6).unwrap();
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert_eq!(s.snapshot().scs.nvic_pending[1] & (1 << 6), 1 << 6);
}

#[test]
fn wfe_primask_requires_sevonpend_event_for_masked_irq() {
    for sevonpend in [false, true] {
        let mut s = machine(&[0xbf20, 0x2001]);
        s.cpu_mut().primask = true;
        s.cpu_write32(0xe000_e104, 1 << 6).unwrap();
        if sevonpend {
            s.cpu_write32(0xe000_ed10, 1 << 4).unwrap();
        }
        assert!(s.step_one());
        assert!(s.is_sleeping());
        s.cpu_write32(0xe000_e204, 1 << 6).unwrap();
        assert!(s.step_one());
        assert_eq!(s.is_sleeping(), !sevonpend);
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, 0);
    }
}

#[test]
fn sleeponexit_with_sleepdeep_stops() {
    let mut s = machine(&[0xe7fe]);
    s.cpu_write32(0xe000_ed10, (1 << 1) | (1 << 2)).unwrap();
    s.cpu_write32(0xe000_e014, 3).unwrap();
    s.cpu_write32(0xe000_e010, 7).unwrap();
    for _ in 0..8 {
        if !s.step_one() {
            break;
        }
    }
    assert!(s.is_sleeping());
}

#[test]
fn exception_entry_and_return_set_wfe_event_register() {
    let mut s = machine(&[0xdf00, 0xbf20, 0xbf20]);
    s.bus_mut()
        .load_flash(11 * 4, &0x0800_0081u32.to_le_bytes());
    s.bus_mut().load_flash(0x80, &[0x20, 0xbf, 0x70, 0x47]);
    assert!(s.step_one());
    assert!(s.event_register());
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
    assert!(s.step_one());
    assert!(s.event_register());
    assert!(s.step_one());
    assert!(!s.is_sleeping());
    assert!(!s.event_register());
    assert!(s.step_one());
    assert!(s.is_sleeping());
}

#[test]
fn sleeponexit_and_sleepdeep() {
    let mut s = machine(&[0xbf30, 0x2001]);
    s.cpu_write32(0xe000_ed10, 1 << 1).unwrap();
    s.cpu_write32(0xe000_e014, 3).unwrap();
    s.cpu_write32(0xe000_e010, 7).unwrap();
    s.step_one();
    while s.current_tick() < Tick(6) {
        s.step_one();
    }
    assert!(s.is_sleeping());
    let mut deep = machine(&[0xbf30]);
    deep.cpu_write32(0xe000_ed10, 1 << 2).unwrap();
    assert!(deep.step_one());
    deep.run_until(Tick(1000000));
    assert!(deep.is_sleeping());
}

fn rx_machine() -> Stm32f103System {
    let mut s = machine(&[0xbf30, 0x2101, 0xe7fe]);
    s.bus_mut().load_flash(0xa0, &0x6808u16.to_le_bytes());
    s.bus_mut().load_flash(0xa2, &0x6010u16.to_le_bytes());
    s.bus_mut().load_flash(0xa4, &0x4770u16.to_le_bytes());
    s.cpu_mut().r[1] = 0x4000_4404;
    s.cpu_mut().r[2] = 0x2000_0000;
    s.cpu_write32(0x4002_1018, 4).unwrap();
    s.cpu_write32(0x4002_101c, 1 << 17).unwrap();

    s.cpu_write32(0x4000_4408, 10).unwrap();
    s.cpu_write32(0x4000_440c, (1 << 13) | (1 << 2) | (1 << 5))
        .unwrap();
    s.cpu_write32(0xe000_e104, 1 << 6).unwrap();
    s
}

#[test]
fn usart2_rxne_line_drops_after_handler_reads_dr_at_same_tick_across_chunks() {
    let run = |chunk: u64| {
        let mut s = rx_machine();
        s.step_one();
        assert!(s.is_sleeping());
        assert!(s.push_rx_on_pin(PortId::A, 3, b'Z' as u16, Tick(2)));
        let due = s
            .bus()
            .usart(mimop_stm32f103::usart::UsartId::Two)
            .frame_ticks()
            .unwrap()
            + 2;
        while s.current_tick().0 < due + 4 {
            s.run_until(Tick((s.current_tick().0 + chunk).min(due + 4)));
            assert!(!s.is_halted());
        }
        assert_eq!(
            s.peek(0x2000_0000, 4),
            Some(b'Z' as u32),
            "{:?}",
            s.snapshot()
        );
        if chunk == 1000 {
            assert!(s.sleep_ff_ticks() > 0);
        }
        assert_eq!(s.snapshot().scs.nvic_line[1] & (1 << 6), 0);
        s.snapshot()
    };
    let reference = run(1);
    let mut stepped = rx_machine();
    stepped.step_one();
    assert!(stepped.push_rx_on_pin(PortId::A, 3, b'Z' as u16, Tick(2)));
    let due = stepped
        .bus()
        .usart(mimop_stm32f103::usart::UsartId::Two)
        .frame_ticks()
        .unwrap()
        + 2;
    while stepped.current_tick() < Tick(due + 4) {
        stepped.step_one();
    }
    assert_eq!(stepped.snapshot(), reference);
    for chunk in [2, 17, 1000] {
        assert_eq!(run(chunk), reference);
    }
}

#[test]
fn pending_irq_survives_quiet_steps_until_cpsie() {
    // PM0056 §2.1.3: clearing PRIMASK makes an already pending IRQ eligible.
    let mut s = machine(&[0xbf00, 0xbf00, 0xb662, 0xe7fe]);
    s.bus_mut()
        .load_flash(22 * 4, &0x0800_0081u32.to_le_bytes());
    s.cpu_mut().primask = true;
    s.cpu_write32(0xe000_e100, 1 << 6).unwrap();
    s.cpu_write32(0xe000_e200, 1 << 6).unwrap();
    for _ in 0..3 {
        assert!(s.step_one());
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, 0);
    }
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 22);
}
#[test]
fn standby_pin_reboots_and_flags_clear() {
    let mut s = machine(&[0xbf30, 0xe7fe]);
    for (a, v) in [
        (0xe000ed10, 4),
        (0x4002101c, 1 << 28),
        (0x40007000, 2),
        (0x40007004, 256),
        (0x40021018, 4),
        (0x40010800, 0x44444440),
        (0x20000000, 42),
    ] {
        s.cpu_write32(a, v).unwrap();
    }
    s.bus_mut().gpio_mut(PortId::A).set_external(0, Some(false));
    s.run_until(Tick(10000));
    assert!(s.is_sleeping());
    let mut fork = s.fork().unwrap();
    for m in [&mut s, &mut fork] {
        m.bus_mut().gpio_mut(PortId::A).set_external(0, Some(true));
        assert!(m.step_one());
        assert_eq!(m.cpu_read32(0x20000000), Ok(0));
        m.cpu_write32(0x4002101c, 1 << 28).unwrap();
        assert_eq!(m.cpu_read32(0x40007004), Ok(3));
        m.cpu_write32(0x40007000, 12).unwrap();
        assert_eq!(m.cpu_read32(0x40007004), Ok(0));
    }
}
