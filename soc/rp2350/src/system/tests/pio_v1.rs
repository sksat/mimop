use super::*;
use mimop::state::SaveState;

fn parked() -> Rp2350System {
    let mut s = Rp2350System::new();
    park_core0_b_dot(&mut s);
    s
}

#[test]
fn forced_irq_and_ctrl_wrap_to_neighbours() {
    let mut s = parked();
    sysbus_write32(&mut s, PIO2_BASE + 0xd8, 0xc01f);
    assert_eq!(s.periph.pio0.irq_flags, 128);
    sysbus_write32(&mut s, PIO0_BASE, (1 << 24) | (1 << 16) | (1 << 20));
    assert_eq!(s.periph.pio1.ctrl(), 1);
    assert_eq!(s.periph.pio2.ctrl(), 1);
}

#[test]
fn linked_wait_observes_previous_cycle_in_both_paths() {
    for batch in [false, true] {
        let mut s = parked();
        s.periph.pio0.instr_mem[0] = 0xc018;
        s.periph.pio1.instr_mem[0] = 0x20c0;
        s.periph.pio1.instr_mem[1] = 0x0001;
        sysbus_write32(&mut s, PIO0_BASE, (1 << 24) | (1 << 20) | 1);
        if batch {
            s.run_until(Tick(2));
        } else {
            assert!(s.step_one());
            assert_eq!(s.periph.pio1.sm[0].pc, 0);
            assert!(s.step_one());
        }
        assert_eq!(s.periph.pio1.sm[0].pc, 1);
        assert_eq!(s.periph.pio1.irq_flags, 0);
    }
}

#[test]
fn irq_wait_resumes_after_restore_and_cpu_clear() {
    let mut s = parked();
    s.periph.pio2.instr_mem[0] = 0xc038;
    s.periph.pio2.set_ctrl(1, Tick(0));
    assert!(s.step_one());
    assert_eq!(s.periph.pio0.irq_flags, 1);
    s.restore_state(&s.save_state().unwrap()).unwrap();
    assert!(s.step_one());
    assert_eq!(s.periph.pio2.sm[0].pc, 0);
    sysbus_write32(&mut s, PIO0_BASE + 0x30, 1);
    assert!(s.step_one());
    assert_eq!(s.periph.pio2.sm[0].pc, 1);
}

#[test]
fn dma_storage_is_directional_and_escapes() {
    let mut s = parked();
    let addr = PIO2_BASE + 0x128;
    for (mode, value, expected) in [
        (0x4000, 123, 0),
        (0xc000, 456, 0),
        (0, 789, 0),
        (0x8000, 321, 123),
    ] {
        sysbus_write32(&mut s, PIO2_BASE + 0xd0, mode);
        assert!(!dma_access_stays_local(&s.periph, addr, true));
        assert!(!dma_access_stays_local(&s.periph, addr, false));
        let mut bus = s.make_dma_bus();
        assert!(bus.write32(addr, value));
        assert_eq!(bus.read32(addr), Some(expected));
    }
}

#[test]
fn relocated_pins_cross_banks_and_reset_independently() {
    for batch in [false, true] {
        let mut s = parked();
        for pin in [0, 16, 32, 47] {
            set_funcsel(&mut s, pin, FUNCSEL_PIO1);
        }
        sysbus_write32(&mut s, PIO1_BASE + 0x168, 16);
        s.set_external_gpio_input(1 << 47);
        let b = &mut s.periph.pio1;
        b.sm_config[0].set_base = 16;
        b.sm_config[0].set_count = 1;
        b.instr_mem[..4].copy_from_slice(&[0x209f, 0xe081, 0xe001, 3]);
        b.set_ctrl(1, Tick(0));
        if batch {
            s.run_until(Tick(12));
        } else {
            for _ in 0..12 {
                assert!(s.step_one());
            }
        }
        assert_eq!(s.resolved_gpio.oe(), 0);
        assert_eq!(s.resolved_gpio_hi.oe(), 1);
        assert_eq!(s.resolved_gpio_hi.out(), 1);
        assert_eq!(sio_pad_input(&s.periph, 8), Some(0x8001));
        assert!(crate::snapshot::pio_snapshot_json(&s).contains("\"gpiobase\":16"));
        assert_eq!(s.periph.pio1.last_gpio_in(), 0x8001_0000);
        s.apply_reset_domains(0, 1 << 12);
        assert_eq!(s.periph.pio1.gpiobase(), 0);
        assert_eq!(s.periph.pio1.ctrl(), 0);
    }
}

fn handlers(s: &mut Rp2350System, dual: bool) {
    const VTOR: u32 = 0x2000_2000;
    s.scs0.write(0xd08, VTOR);
    if dual {
        s.launch_core1(0x2000_0001, 0x2007_0000, VTOR);
    }
    for irq in 15..=20 {
        s.bus
            .sram_mut()
            .load(VTOR + (16 + irq) * 4, &0x2000_1001u32.to_le_bytes());
    }
    // BX LR permits the same level to trigger again after return.
    s.bus.sram_mut().load(0x2000_1000, &0x4770u16.to_le_bytes());
    s.nvic0.write_reg(0x100, 63 << 15);
    if dual {
        s.nvic1.write_reg(0x100, 63 << 15);
    }
}

#[test]
fn forced_and_late_enabled_lines_refuse_windows_without_machines() {
    for (i, base) in [PIO0_BASE, PIO1_BASE, PIO2_BASE].into_iter().enumerate() {
        for line in 0..2 {
            let mut s = parked();
            s.launch_core1(0x2000_0001, 0x2007_0000, 0);
            let irq = 15 + i as u8 * 2 + line;
            let inte = base + 0x170 + 12 * u32::from(line);
            sysbus_write32(&mut s, inte + 4, 1);
            assert!(s.cpu_only_window(Tick(32)).is_none());
            assert!(s.step_one());
            assert!(s.nvic0.is_pending(irq) && s.nvic1.is_pending(irq));
            sysbus_write32(&mut s, inte + 4, 0);
            sysbus_write32(&mut s, base + 0x34, 128);
            assert!(s.step_one());
            assert_eq!(s.irq_lines, [0; 2]);
            sysbus_write32(&mut s, inte, 1 << 15);
            assert!(s.cpu_only_window(Tick(32)).is_none());
            assert!(s.step_one());
            assert_eq!(s.irq_lines, [1 << irq; 2]);
        }
    }
}

#[test]
fn neighbour_irq_wakes_both_sleepers_at_window_boundary() {
    let mut s = parked();
    handlers(&mut s, true);
    s.bus
        .sram_mut()
        .load(0x2000_0000, &[0x30, 0xbf, 0xfe, 0xe7]);
    sysbus_write32(&mut s, PIO2_BASE + 0x17c, 1 << 8);
    s.periph.pio0.instr_mem[0] = 0xc008;
    s.periph.pio0.clkdiv[0].int = 40;
    s.periph.pio0.set_ctrl(1, Tick(0));
    s.run_until(Tick(39));
    assert!(s.batched_ticks() > 0);
    assert!(s.asleep_skipped_ticks() > 0);
    assert!(s.is_wfi_sleeping(0) && s.is_wfi_sleeping(1));
    s.run_until(Tick(41));
    assert!(!s.is_wfi_sleeping(0) && !s.is_wfi_sleeping(1));
    assert!(s.nvic0.is_active(20) && s.nvic1.is_active(20));
}

#[test]
fn dma_fills_tx_before_pull_raises_tx_not_full() {
    let mut s = parked();
    for i in 0..3 {
        sysbus_write32(&mut s, PIO1_BASE + PIO_TXF0, i);
    }
    sysbus_write32(&mut s, PIO1_BASE + 0x170, 1 << 4);
    s.periph.pio1.instr_mem[0] = 0x80a0;
    s.periph.pio1.set_ctrl(1, Tick(0));
    program_ch0_m2m(
        &mut s,
        0x2000_3000,
        PIO1_BASE + PIO_TXF0,
        1,
        CTRL_EN | CTRL_DATA_SIZE_WORD | CTRL_TREQ_UNPACED,
    );
    assert!(s.step_one());
    assert_eq!(s.periph.pio1.read_reg(0xc) & 15, 3);
    assert!(s.nvic0.is_pending(17));
}
mod properties;

#[test]
fn linked_irq_bounds_dual_quantum_and_inline_dma() {
    for dma in [false, true] {
        let make = || {
            let mut s = parked();
            handlers(&mut s, true);
            sysbus_write32(&mut s, PIO1_BASE + 0x170, 1 << 8);
            s.periph.pio0.instr_mem[0] = 0xc018;
            s.periph.pio0.clkdiv[0].int = 96;
            s.periph.pio0.set_ctrl(1, Tick(0));
            if dma {
                program_ch0_m2m(
                    &mut s,
                    0x2000_3000,
                    PIO2_BASE + PIO_TXF0,
                    16,
                    CTRL_EN | CTRL_DATA_SIZE_WORD | (16 << 17),
                );
            }
            s
        };
        let mut reference = make();
        let mut batch = make();
        assert_eq!(batch.cpu_only_window(Tick(110)).unwrap().0, Tick(95));
        batch.run_until(Tick(100));
        for _ in 0..100 {
            assert!(reference.step_one());
        }
        assert!(batch.batched_ticks() >= 95);
        assert!(batch.nvic0.is_active(17) || batch.nvic0.is_pending(17));
        compare_execution(&batch, &reference);
        assert!(batch.save_state().unwrap() == reference.save_state().unwrap());
    }
}

#[test]
fn disabled_sm_forced_instructions_sample_current_pads() {
    let mut s = parked();
    sysbus_write32(&mut s, PIO1_BASE + 0x38, u32::MAX);
    for base in [0, 16] {
        enable_pads(&mut s, &[base + 2, base + 7]);
        sysbus_write32(&mut s, PIO1_BASE + 0x168, base);
        s.set_external_gpio_input(1 << (base + 2));
        // WAIT 1 JMPPIN + 2 uses the selected window even before the first SM clock.
        sysbus_write32(&mut s, PIO1_BASE + 0xd8, 0x20e2);
        assert!(s.periph.pio1.sm[0].stall.is_none());
        s.set_external_gpio_input(1 << (base + 7));
        // MOV X, PINS must see changes between forced instructions.
        sysbus_write32(&mut s, PIO1_BASE + 0xd8, 0xa020);
        assert_eq!(s.periph.pio1.sm[0].x, 1 << 7);
    }
}

#[test]
fn gpiobase_and_irq_force_follow_independent_block_resets_and_restore() {
    let mut s = parked();
    sysbus_write32(&mut s, PIO1_BASE + 0x168, 16);
    sysbus_write32(&mut s, PIO2_BASE + 0x180, 1);
    let saved = s.save_state().unwrap();
    s.apply_reset_domains(0, 1 << 12);
    assert!(!s.periph.relocated());
    assert!(s.periph.pio_irq_enabled());
    s.apply_reset_domains(0, 1 << 13);
    assert!(!s.periph.pio_irq_enabled());
    s.restore_state(&saved).unwrap();
    assert!(s.periph.relocated());
    assert!(s.periph.pio_irq_enabled());
}

// RP2350 §§10.6.1, 11.1.1, 11.7 CTRL. A disconnected peer drives zero.
#[test]
fn accessctrl_severs_both_directions() {
    let mut s = parked();
    sysbus_write32(&mut s, 0x4006004c, 0xacce00fe);
    for (from, to, idx) in [
        (PIO0_BASE, PIO1_BASE, 24),
        (PIO1_BASE, PIO0_BASE, 8),
        (PIO0_BASE, PIO2_BASE, 8),
        (PIO2_BASE, PIO0_BASE, 24),
    ] {
        sysbus_write32(&mut s, from, if idx == 8 { 0x05010000 } else { 0x05100000 });
        sysbus_write32(&mut s, from + 0xd8, 0xc000 | idx);
        assert_eq!(sysbus_read32(&mut s, to + 0x30), 0);
        sysbus_write32(&mut s, to + 0x34, 1);
        sysbus_write32(&mut s, from + 0xd8, 0xc040 | idx);
        assert_eq!(sysbus_read32(&mut s, to + 0x30), 1);
        sysbus_write32(&mut s, from + 0xcc, if idx == 8 { 0x48 } else { 0x50 });
        sysbus_write32(&mut s, from + 0xd8, 0xa025);
        let b = if from == PIO0_BASE {
            &s.periph.pio0
        } else if from == PIO1_BASE {
            &s.periph.pio1
        } else {
            &s.periph.pio2
        };
        assert_eq!(b.sm[0].x, 0);
        assert_eq!(sysbus_read32(&mut s, to), 0);
        sysbus_write32(&mut s, to + 0x30, 1);
    }
    sysbus_write32(&mut s, PIO0_BASE + 0xcc, 31 << 12);
    s.periph.pio0.instr_mem[..3].copy_from_slice(&[0xc038, 0x2058, 0x20d8]);
    s.periph.pio1.irq_flags = 1;
    s.periph.pio0.set_ctrl(1, Tick(0));
    assert!(s.step_one());
    s.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(8));
    assert_eq!(s.periph.pio0.sm[0].pc, 2);
    sysbus_write32(&mut s, 0x40060008, 0xacce0001);
    assert!(s.step_one());
    assert_eq!(s.periph.pio0.sm[0].pc, 3);
}

// RP2350 §§10.6.1, 11.1.1. Mask physical pins before any SM mapping.
#[test]
fn accessctrl_filters_each_window() {
    for (base, off, mask) in [(0, 12, 1 << 31), (16, 16, 1 << 15)] {
        let mut s = parked();
        sysbus_write32(&mut s, PIO0_BASE + 0x38, u32::MAX);
        enable_pads(&mut s, &[31, 47]);
        s.set_external_gpio_input((1 << 31) | (1 << 47));
        sysbus_write32(&mut s, PIO0_BASE + 0x168, base);
        sysbus_write32(&mut s, 0x4006004c, 0xacce00ff);
        sysbus_write32(&mut s, PIO0_BASE + 0xd8, 0xa020);
        assert_eq!(s.periph.pio0.sm[0].x, 0);
        sysbus_write32(&mut s, 0x40060000 + off, mask);
        sysbus_write32(&mut s, PIO0_BASE + 0xd8, 0xa020);
        assert_eq!(s.periph.pio0.sm[0].x, 1 << 31);
        sysbus_write32(&mut s, 0x40060000 + off, 0);
        assert_eq!(s.periph.pio0.last_gpio_in(), 0);
        s.periph.pio0.instr_mem[0] = 0x209f;
        s.periph.pio0.set_ctrl(1, Tick(0));
        s.run_until(Tick(8));
        assert_eq!(s.periph.pio0.sm[0].pc, 0);
    }
}

// RP2350 §10.6.1 and tables 677, 679. Null selection persists after revocation.
#[test]
fn secure_functions_are_disconnected_at_selection_and_grant() {
    for (pin, func, offset) in [
        (47, 8, 0x54),
        (12, 0, 0x80),
        (8, 1, 0x94),
        (4, 2, 0xa4),
        (2, 3, 0x88),
        (0, 4, 0x8c),
        (1, 9, 0x58),
        (24, 9, 0xc0),
        (0, 9, 0xe4),
        (15, 10, 0x48),
        (14, 11, 0xa0),
        (58, 0, 0xe4),
        (56, 2, 0xa4),
        (63, 11, 0xa0),
    ] {
        let mut s = parked();
        let ctrl = if pin >= 56 {
            0x40030004 + 8 * (pin - 56)
        } else {
            IO_BANK0_BASE + 4 + 8 * pin
        };
        let mask = 0x4006000c + 4 * (pin / 32);
        sysbus_write32(&mut s, ctrl, func | 0x1000);
        assert_eq!(sysbus_read32(&mut s, ctrl) & 31, func);
        sysbus_write32(&mut s, mask, 1 << (pin % 32));
        assert_eq!(sysbus_read32(&mut s, ctrl) & 0x101f, 0x101f, "{pin}");
        sysbus_write32(&mut s, ctrl, func);
        assert_eq!(sysbus_read32(&mut s, ctrl) & 31, 31);
        sysbus_write32(&mut s, 0x40060000 + offset, 0xacce00ff);
        assert_eq!(sysbus_read32(&mut s, ctrl) & 31, 31);
        sysbus_write32(&mut s, ctrl, func);
        assert_eq!(sysbus_read32(&mut s, ctrl) & 31, func);
    }
}

// §§11.5.6.3 and 11.7. Synchronisers run on clk_sys, before window selection.
#[test]
fn synchronised_and_bypassed_inputs_survive_restore() {
    for base in [0, 16] {
        for batched in [true, false] {
            let mut s = parked();
            enable_pads(&mut s, &[base + 30, base + 31]);
            sysbus_write32(&mut s, PIO0_BASE + 0x168, base);
            sysbus_write32(&mut s, PIO0_BASE + 0x38, 1 << 30);
            sysbus_write32(&mut s, PIO0_BASE + 0x48, 0xa020);
            sysbus_write32(&mut s, PIO0_BASE + 0xcc, 0);
            sysbus_write32(&mut s, PIO0_BASE, 1);
            s.set_external_gpio_input(3u64 << (base + 30));
            for (t, x) in [(1, 1 << 30), (2, 0), (3, 1 << 31), (4, 0)] {
                if batched {
                    s.run_until(Tick(t));
                } else {
                    assert!(s.step_one());
                }
                assert_eq!(s.periph.pio0.sm[0].x, x, "tick {t}");
                if t == 1 {
                    s.restore_state(&s.save_state().unwrap()).unwrap();
                    s.set_external_gpio_input(0);
                }
            }
        }
    }
}

// §§11.5.6.3, 11.5.7. Forced WAIT uses the input synchroniser even without IMEM.
#[test]
fn forced_wait_retries_with_synchronised_input_after_restore() {
    let mut s = parked();
    enable_pads(&mut s, &[3]);
    sysbus_write32(&mut s, PIO0_BASE + 0xd8, 0x2083);
    s.set_external_gpio_input(8);
    s.step_one();
    s.restore_state(&s.save_state().unwrap()).unwrap();
    s.run_until(Tick(2));
    assert_eq!(s.periph.pio0.read_reg(0xcc) >> 31, 1);
    s.step_one();
    assert_eq!(s.periph.pio0.read_reg(0xcc) >> 31, 0);
    assert_eq!(s.periph.pio0.next_due(), None);
}

// §§10.6.1, 11.1.1, 11.4.2–4. All pin selectors share the filtered window.
#[test]
fn hidden_pin_is_low_for_every_instruction_source() {
    for base in [0, 16] {
        let mut s = parked();
        enable_pads(&mut s, &[base + 3]);
        s.set_external_gpio_input(8 << base);
        sysbus_write32(&mut s, PIO0_BASE + 0x168, base);
        sysbus_write32(&mut s, PIO0_BASE + 0x38, u32::MAX);
        sysbus_write32(&mut s, PIO0_BASE + 0xcc, 3 << 24);
        sysbus_write32(&mut s, PIO0_BASE + 0xdc, 3 << 15);
        sysbus_write32(&mut s, 0x4006004c, 0xacce00ff);
        for instr in [0x2083, 0x20a0, 0x20e0] {
            sysbus_write32(&mut s, PIO0_BASE + 0xd8, instr);
            assert_eq!(s.periph.pio0.read_reg(0xcc) >> 31, 1);
            sysbus_write32(&mut s, PIO0_BASE + 0xd8, 0xa042);
        }
        for instr in [0x4001, 0x00c5, 0xa020] {
            sysbus_write32(&mut s, PIO0_BASE + 0xd8, instr);
        }
        let sm = &s.periph.pio0.sm[0];
        assert_eq!((sm.isr, sm.pc, sm.x), (0, 0, 0));
    }
}

// §11.5.6.3. The history starts when RESETS releases a PIO, or with its first register write.
#[test]
fn input_history_starts_with_the_first_use_of_a_pio() {
    for released in [false, true] {
        let mut s = parked();
        enable_pads(&mut s, &[3]);
        sysbus_write32(&mut s, IO_BANK0_BASE + 4 + 8 * 3, FUNCSEL_SIO as u32);
        sysbus_write32(&mut s, SIO_BASE + 0x38, 8);
        sysbus_write32(&mut s, SIO_BASE + 0x18, 8);
        assert!(!s.periph.keeps_pio_inputs());
        s.run_until(Tick(10));
        if released {
            sysbus_write32(&mut s, 0x4002_0000 + 0x3000, 1 << 11);
        } else {
            sysbus_write32(&mut s, PIO0_BASE + 0x48, 0xa042);
        }
        assert!(s.periph.keeps_pio_inputs());
        s.run_until(Tick(20));
        // The output falls, and `mov x, pins` still sees the old level in the same clock.
        sysbus_write32(&mut s, SIO_BASE + 0x20, 8);
        sysbus_write32(&mut s, PIO0_BASE + 0xd8, 0xa020);
        assert_eq!(s.periph.pio0.sm[0].x & 8, 8, "released {released}");
        s.run_until(Tick(22));
        sysbus_write32(&mut s, PIO0_BASE + 0xd8, 0xa020);
        assert_eq!(s.periph.pio0.sm[0].x & 8, 0, "released {released}");
    }
}
