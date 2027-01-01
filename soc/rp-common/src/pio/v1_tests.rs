use super::{block::PioBlockV1 as Block, instruction::*};
use crate::write_kind::WriteKind;
use mimop::time::Tick;

fn write(p: &mut Block, offset: u32, value: u32) {
    p.write_reg(offset, value, WriteKind::Normal, Tick(0));
}
#[test]
fn v1_only_encodings() {
    let ss = SideSetConfig::none();
    for raw in [
        0x20e3, 0xa061, 0x8010, 0x809b, 0xc00f, 0xc01e, 0x20cf, 0x20df,
    ] {
        assert!(decode(raw, ss).is_none());
        assert_eq!(encode(&decode_v1(raw, ss).unwrap(), ss), raw);
    }
    for raw in [0x8011, 0x809c, 0x8030, 0x20e4, 0xc080] {
        assert!(decode_v1(raw, ss).is_none());
    }
}
#[test]
fn irq_snapshot_and_set_priority() {
    let mut p = Block::new();
    p.instr_mem[..4].copy_from_slice(&[0xc007, 0x20c7, 0x20c7, 0xc047]);
    for (pc, sm) in (0..).zip(&mut p.sm) {
        sm.pc = pc;
    }
    p.set_ctrl(15, Tick(0));
    p.step(Tick(1), 0);
    assert_eq!(p.irq_flags, 128);
    assert_eq!((p.sm[1].pc, p.sm[2].pc), (1, 2));
    p.step(Tick(2), 0);
    assert_eq!((p.sm[1].pc, p.sm[2].pc), (2, 3));
    assert_eq!(p.irq_flags, 0);
}
#[test]
fn irq_wait_survives_restore_without_reasserting() {
    for forced in [false, true] {
        let mut p = Block::new();
        p.instr_mem[0] = 0xc027;
        p.set_ctrl(1, Tick(0));
        if forced {
            write(&mut p, 0xd8, 0xc027);
        }
        p.step(Tick(1), 0);
        assert_eq!(p.irq_flags, 128);
        let mut q: Block = postcard::from_bytes(&postcard::to_allocvec(&p).unwrap()).unwrap();
        q.restore_caches();
        write(&mut q, 0x30, 128);
        q.step(Tick(2), 0);
        assert_eq!(q.irq_flags, 0);
        assert_eq!(q.sm[0].pc, u8::from(!forced));
        assert!(q.sm[0].stall.is_none());
    }
}
#[test]
fn input_window_and_jmppin_wrap() {
    let mut p = Block::new();
    write(&mut p, 0xd0, 2);
    p.sm_config[0].in_base = 31;
    p.sm_config[0].jmp_pin = 31;
    p.sm_config[0].out_count = 3;
    p.instr_mem[..5].copy_from_slice(&[0xa020, 0x4000, 0x2022, 0x20e3, 0xa061]);
    p.set_ctrl(1, Tick(0));
    for t in 1..=5 {
        p.step(Tick(t), u32::MAX);
    }
    assert_eq!(p.sm[0].x, 3);
    assert_eq!(p.sm[0].isr, 3);
    assert_eq!(p.sm[0].pc, 5);
    assert_eq!(p.gpio_oe(), 3);
}
#[test]
fn storage_and_irq_status() {
    let mut p = Block::new();
    p.sm[0].isr = 123;
    p.sm[0].y = 6;
    write(&mut p, 0xd0, 0xc000);
    write(&mut p, 0xd8, 0x8010);
    write(&mut p, 0xd8, 0x809a);
    assert_eq!(p.sm[0].osr, 123);
    assert_eq!(p.sm[0].osr_shift_count, 0);
    write(&mut p, 0xcc, 0x46);
    p.irq_flags = 64;
    write(&mut p, 0xd8, 0xa025);
    assert_eq!(p.sm[0].x, u32::MAX);
}
#[test]
fn join_changes_flush_even_between_equal_depths() {
    let mut p = Block::new();
    for (join, depths) in [
        (0, (4, 4)),
        (1 << 30, (8, 0)),
        (2 << 30, (0, 8)),
        (3 << 30, (0, 0)),
        (0x8000, (4, 0)),
        (0x4000, (4, 0)),
        (0xc000, (4, 0)),
    ] {
        write(&mut p, 0xd0, join);
        assert_eq!(p.read_reg(0xd0), join);
        assert_eq!(p.read_reg(0xc), 0);
        assert!(p.valid_saved_state());
        let f = &p.fifo[0];
        assert_eq!((f.tx_depth_config(), f.rx_depth_config()), depths);
        if depths.1 == 0 {
            assert_eq!(p.read_reg(4) & 0x101, 0x101);
            assert_eq!(p.read_reg(0x16c) & 1, 0);
            assert_eq!(p.dreq_mask() & 16, 0);
        }
        if depths.0 != 0 {
            p.fifo[0].tx_push(1);
            write(&mut p, 0xd0, join | 7);
            assert_eq!(p.fifo[0].tx_level(), 1);
        }
    }
    write(&mut p, 0xd0, 0xc000c000);
    assert_eq!(p.read_reg(0xd0), 0xc000);
    p.fifo[0].set_join(false, false);
    assert!(!p.valid_saved_state());
}
#[test]
fn v1_register_layout() {
    let mut p = Block::new();
    assert_eq!(p.read_reg(0x44), 0x10200404);
    write(&mut p, 0x168, u32::MAX);
    assert_eq!(p.gpiobase(), 16);
    assert_eq!(p.read_reg(0x168), 16);
    p.write_reg(0x168, 16, WriteKind::Clr, Tick(1));
    assert_eq!(p.gpiobase(), 0);
    for offset in [0x170, 0x174, 0x17c, 0x180] {
        write(&mut p, offset, u32::MAX);
        assert_eq!(p.read_reg(offset), 0xffff);
    }
    write(&mut p, 0x34, 0xff);
    assert_eq!(p.read_reg(0x16c), 0xfff0);
    for status in [0x10, 0x22, 0x47, 0x57] {
        write(&mut p, 0xcc, status);
        assert_eq!(p.read_reg(0xcc), status);
    }
    write(&mut p, 0xd0, 0x3fff);
    assert_eq!(p.read_reg(0xd0), 31);
}
#[test]
fn storage_access_is_directional_and_keeps_words() {
    let mut p = Block::new();
    for i in 0..4 {
        let shift = 0xd0 + 0x18 * i;
        for j in 0..4 {
            let offset = 0x128 + 16 * i + 4 * j;
            let word = offset * 3;
            write(&mut p, shift, 0x4000);
            write(&mut p, offset, word);
            assert_eq!(p.read_reg(offset), 0);
            write(&mut p, shift + 8, 0x8098 + j);
            assert_eq!(p.sm[i as usize].osr, word);
            for mode in [0xc000, 0, 0x8000] {
                write(&mut p, shift, mode);
                write(&mut p, offset, 0xdead);
                assert_eq!(p.read_reg(offset), if mode == 0x8000 { word } else { 0 });
            }
            p.sm[i as usize].isr = word + 1;
            write(&mut p, shift + 8, 0x8018 + j);
            assert_eq!(p.read_reg(offset), word + 1);
        }
    }
    assert!(p.valid_saved_state());
}

#[test]
fn sampled_step_emits_effects_without_changing_flags() {
    let mut p = Block::new();
    p.instr_mem[0] = 0xc01b;
    p.instr_mem[1] = 0xc04f;
    p.sm[1].pc = 1;
    p.set_ctrl(3, Tick(0));
    assert_eq!(p.run_cycle(Tick(1), 0), (1 << 19) | (1 << 39));
    assert_eq!(p.irq_flags, 0);
}

#[test]
fn exec_irq_wait_does_not_reissue_after_acknowledgement() {
    let mut p = Block::new();
    p.sm[0].x = 0xc025;
    p.instr_mem[0] = 0xa081;
    p.set_ctrl(1, Tick(0));
    p.step(Tick(1), 0);
    p.step(Tick(2), 0);
    assert_eq!(p.irq_flags, 32);
    write(&mut p, 0x30, 32);
    p.step(Tick(3), 0);
    assert_eq!(p.irq_flags, 0);
    assert_eq!(p.sm[0].pc, 1);
    assert!(p.sm[0].stall.is_none());
}

#[test]
fn storage_mode_polls_as_an_empty_and_full_rx_fifo() {
    let mut p = Block::new();
    write(&mut p, 0xd0, 0x4000);
    write(&mut p, 0x128, 123);
    assert_eq!(p.poll_peek(4), Some(0x0f00_0f01));
    assert_eq!(p.poll_peek(12), Some(0));
    assert_eq!(p.poll_peek(0x128), None);
}

// §11.7 CTRL. Disable gates execution but the fractional dividers keep phase.
#[test]
fn restart_synchronises_even_disabled_dividers() {
    let mut p = Block::new();
    p.instr_mem.fill(0xa042);
    for i in 0..2 {
        write(&mut p, 0xc8 + 24 * i, 0x28000);
    }
    p.set_ctrl(0x301, Tick(0));
    p.step(Tick(2), 0);
    p.set_ctrl(3, Tick(3));
    assert_eq!(p.next_due(), Some(Tick(5)));
    p.step(Tick(5), 0);
    p.set_ctrl(2, Tick(6));
    p.step(Tick(7), 0);
    p.set_ctrl(3, Tick(8));
    p.step(Tick(10), 0);
    assert_eq!((p.sm[0].pc, p.sm[1].pc), (3, 3));
}
// §§11.4.5, 11.4.10, 11.5.7. Only the instruction in the EXEC latch delays.
#[test]
fn forced_replacement_and_exec_delay() {
    let mut p = Block::new();
    write(&mut p, 0xd8, 0x2080);
    assert_ne!(p.read_reg(0xcc) >> 31, 0);
    write(&mut p, 0xd8, 0xa042);
    assert_eq!(p.read_reg(0xcc) >> 31, 0);
    p.sm_config[0].side_set.count = 1;
    write(&mut p, 0xd8, 0xf721);
    assert_eq!((p.gpio_out(), p.sm[0].delay_remaining), (1, 0));
    p.sm[0].x = 0xf343;
    p.instr_mem[0] = 0xa581;
    p.set_ctrl(1, Tick(0));
    p.step(Tick(1), 0);
    assert_eq!(p.sm[0].delay_remaining, 0);
    assert_eq!(p.read_reg(0xcc) >> 31, 0);
    p.step(Tick(2), 0);
    assert_eq!(
        (p.sm[0].pc, p.sm[0].y, p.sm[0].delay_remaining, p.gpio_out()),
        (1, 3, 3, 1)
    );
}

// §11.4.2. An untaken forced branch must not advance even when target is PC+1.
#[test]
fn forced_branch_to_fallthrough() {
    let mut p = Block::new();
    p.sm[0].x = 1;
    write(&mut p, 0xd8, 0x21);
    assert_eq!(p.sm[0].pc, 0);
}

// §11.4.5. Cached OUT EXEC discards its delay too.
#[test]
fn repeated_out_exec() {
    let mut p = Block::new();
    p.instr_mem[0] = 0x65e0;
    p.sm_config[0].wrap_top = 0;
    p.set_ctrl(1, Tick(0));
    for t in [1, 3] {
        p.sm[0].osr = 0xe020 + t as u32;
        p.step(Tick(t), 0);
        assert_eq!(p.sm[0].delay_remaining, 0);
        p.step(Tick(t + 1), 0);
        assert_eq!(p.sm[0].x, t as u32);
    }
}

// §§11.5.4.2, 11.7 FDEBUG. An initial refill costs a cycle, a trailing one does not.
#[test]
fn refill_and_pull_fence() {
    let mut p = Block::new();
    write(&mut p, 0xd0, 0xa0000);
    p.instr_mem[..4].copy_from_slice(&[0x6020, 0x80a0, 0x6020, 0xa042]);
    for word in [7, 9, 11] {
        write(&mut p, 16, word);
    }
    p.set_ctrl(1, Tick(0));
    for (tick, pc, x, osr, level) in [
        (1, 0, 0, 7, 2),
        (2, 1, 7, 9, 1),
        (3, 2, 7, 9, 1),
        (4, 3, 9, 11, 0),
    ] {
        p.step(Tick(tick), 0);
        assert_eq!(
            (p.sm[0].pc, p.sm[0].x, p.sm[0].osr, p.read_reg(12)),
            (pc, x, osr, level)
        );
        assert_eq!(p.read_reg(8), 0);
    }
}

// §§11.4.6, 11.5.4.1. Preserve the sample across backpressure and drop only on PUSH NOBLOCK.
#[test]
fn stalled_input_and_dropped_push() {
    let mut p = Block::new();
    for i in 0..4 {
        p.fifo[0].rx_push(i);
    }
    write(&mut p, 0xd0, 1 << 16);
    p.instr_mem[0] = 0x4000;
    p.set_ctrl(1, Tick(0));
    p.step(Tick(1), 42);
    assert_eq!(p.read_reg(8), 1);
    assert_eq!(p.read_reg_mut(0x20), 0);
    p.step(Tick(2), 13);
    p.sm[0].isr = 77;
    write(&mut p, 0xd8, 0x8000);
    assert_eq!(p.sm[0].isr, 0);
    for word in [1, 2, 3, 42] {
        assert_eq!(p.read_reg_mut(0x20), word);
    }
}

// §§11.4.2, 11.5.4.2. Cached branches must still refill and drive side-set.
#[test]
fn cached_branches_with_refills() {
    let mut p = Block::new();
    p.sm_config[0].side_set.count = 1;
    p.sm_config[0].autopull = true;
    p.instr_mem[..4].copy_from_slice(&[0x6221, 0x1123, 0x1400, 0xa442]);
    p.sm_config[0].wrap_top = 3;
    p.set_ctrl(1, Tick(0));
    let mut r = p.clone();
    for t in 1..1024 {
        if t % 300 == 1 {
            for b in [&mut p, &mut r] {
                b.fifo[0].tx_push(0xa55a55aa);
            }
        }
        p.step(Tick(t), 0);
        r.step_reference(Tick(t), 0);
        assert_eq!(
            postcard::to_allocvec(&p).unwrap(),
            postcard::to_allocvec(&r).unwrap()
        );
    }
}

// §§11.4.1–11.4.12. Check operand fields independently of the decoder.
#[test]
fn v1_instruction_space() {
    for raw in 0..=u16::MAX {
        let operand = raw as u8;
        let src = operand >> 5;
        let valid = match raw >> 13 {
            0 | 3 => true,
            1 => src & 3 != 3 || operand & 31 < 4,
            2 => !matches!(src, 4 | 5),
            4 => matches!(operand & 0x7f, 0 | 0x20 | 0x40 | 0x60 | 0x10 | 0x18..=0x1b),
            5 => operand & 7 != 4 && operand & 24 != 24,
            6 => operand < 128,
            _ => matches!(src, 0 | 1 | 2 | 4),
        };
        let ss = SideSetConfig::none();
        let decoded = decode_v1(raw, ss);
        assert_eq!(decoded.is_some(), valid, "{raw:04x}");
        if let Some(d) = decoded {
            assert_eq!(encode(&d, ss), raw, "{raw:04x}");
        }
    }
}

// §11.7. INTF is processor-only, IRQ_FORCE is visible to both lines and the SMs.
#[test]
fn every_flag_routes_to_both_lines() {
    let mut p = Block::new();
    for line in [0x170, 0x17c] {
        for i in 0..8 {
            let bit = 1 << (8 + i);
            write(&mut p, line, bit);
            write(&mut p, line + 4, bit);
            assert_eq!(p.read_reg(line + 8), bit);
            assert_eq!(p.read_reg(0x30), 0);
            write(&mut p, line + 4, 0);
            write(&mut p, 0x34, 1 << i);
            assert_eq!(p.read_reg(line + 8), bit);
            write(&mut p, 0x30, 1 << i);
            assert_eq!(p.read_reg(line + 8), 0);
        }
    }
}

// §11.7 FSTAT, FDEBUG and FLEVEL. Check each lane at both depths.
#[test]
fn fifo_status_lanes() {
    for i in 0..4 {
        for join in [0, 1, 2, 3] {
            let mut p = Block::new();
            write(&mut p, 0xd0 + 24 * i, join << 30);
            let (tx, rx) = [(4, 4), (8, 0), (0, 8), (0, 0)][join as usize];
            for n in 0..tx {
                write(&mut p, 16 + 4 * i, n);
            }
            for n in 0..rx {
                assert!(p.fifo[i as usize].rx_push(n));
            }
            assert_eq!(p.read_reg(12), (tx + 16 * rx) << (8 * i));
            assert_eq!(
                (p.read_reg(4) >> i) & 0x01010101,
                0x10001 | ((tx == 0) as u32) << 24 | ((rx == 0) as u32) << 8
            );
            write(&mut p, 16 + 4 * i, 42);
            for _ in 0..=rx {
                p.read_reg_mut(32 + 4 * i);
            }
            assert_eq!(p.read_reg(8), 0x10100 << i);
            write(&mut p, 8, 0x100 << i);
            assert_eq!(p.read_reg(8), 0x10000 << i);
        }
    }
}

// §11.7 tables 1038–1056. Reset values apply independently to every SM.
#[test]
fn v1_reset_registers() {
    let p = Block::new();
    for (off, v) in [
        (0, 0),
        (4, 0x0f000f00),
        (8, 0),
        (12, 0),
        (0x30, 0),
        (0x38, 0),
        (0x3c, 0),
        (0x40, 0),
        (0x44, 0x10200404),
        (0x168, 0),
        (0x16c, 0xf0),
    ] {
        assert_eq!(p.read_reg(off), v);
    }
    for i in 0..4 {
        for (off, v) in [
            (0xc8, 0x10000),
            (0xcc, 0x1f000),
            (0xd0, 0xc0000),
            (0xd4, 0),
            (0xdc, 0x14000000),
        ] {
            assert_eq!(p.read_reg(off + 24 * i), v);
        }
    }
}

// RP2350 §11.5.7. INSTR retries independently of SM_ENABLE and CLKDIV.
#[test]
fn forced_pull_retries_on_sys_clock_without_consuming_program_cycles() {
    for enable in [0, 1] {
        let mut p = Block::new();
        write(&mut p, 0xc8, 8 << 16);
        write(&mut p, 0, enable);
        write(&mut p, 0xd8, 0x80a0);
        assert_eq!(p.next_due(), Some(Tick(1)));
        p.step(Tick(1), 0);
        assert_ne!(p.read_reg(0xcc) >> 31, 0);
        write(&mut p, 0x10, 123);
        p.step(Tick(2), 0);
        assert_eq!(p.sm[0].osr, 123);
        assert_eq!(p.read_reg(0xcc) >> 31, 0);
        assert_eq!(p.next_due(), (enable != 0).then_some(Tick(8)));
    }
}

// §11.5.4.2. A delay cycle can change TX DREQ when data arrives.
#[test]
fn delay_refill_bounds_batch() {
    let mut p = Block::new();
    write(&mut p, 0xd0, 0xa0000);
    p.instr_mem[0] = 0xa342;
    p.set_ctrl(1, Tick(0));
    p.step(Tick(1), 0);
    assert_eq!(p.next_non_delay_or_max(), 5);
    write(&mut p, 16, 42);
    assert_eq!(p.next_non_delay_or_max(), 2);
    assert!(p.next_is_instruction_at(2));
    p.step(Tick(2), 0);
    assert_eq!(p.sm[0].osr, 42);
}

// §§10.6.1 and 11.7 table 1070. Only bit 4 is writable. A sample from the
// previous window must not appear on a hidden pin after relocation.
#[test]
fn relocation_filters_the_debug_sample_while_running() {
    let mut p = Block::new();
    p.set_isolation(1 << 16, [false; 2]);
    write(&mut p, 0, 1);
    p.step(Tick(1), 1);
    assert_eq!(p.last_gpio_in(), 1);
    p.write_reg(0x168, u32::MAX, WriteKind::Normal, Tick(1));
    assert_eq!(p.read_reg(0x168), 16);
    assert_eq!(p.last_gpio_in(), 0);
}
