use essiun_core::time::Tick;
use essiun_stm32f411::system::Stm32f411System;

fn machine() -> Stm32f411System {
    let mut s = Stm32f411System::new(None);
    let mut image = [0xff; 0x80];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    for (n, addr) in [
        (3, 0x0800_0051u32),
        (5, 0x0800_0051),
        (6, 0x0800_0051),
        (11, 0x0800_0059),
        (14, 0x0800_0061),
        (15, 0x0800_0069),
    ] {
        image[n * 4..n * 4 + 4].copy_from_slice(&addr.to_le_bytes());
    }
    image[0x40..0x42].copy_from_slice(&0xe7feu16.to_le_bytes());
    for offset in [0x50, 0x58, 0x60] {
        image[offset..offset + 2].copy_from_slice(&0x3001u16.to_le_bytes());
        image[offset + 2..offset + 4].copy_from_slice(&0x4770u16.to_le_bytes());
    }
    for (i, instruction) in [0x4902u16, 0x680a, 0x3201, 0x600a, 0x4770]
        .iter()
        .enumerate()
    {
        image[0x68 + i * 2..0x6a + i * 2].copy_from_slice(&instruction.to_le_bytes());
    }
    image[0x74..0x78].copy_from_slice(&0x2000_0000u32.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn svc_enters_without_a_tick_for_entry_and_primask_escalates() {
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0xdf00u16.to_le_bytes());
    assert!(s.step_one());
    assert_eq!(s.current_tick(), Tick(1));
    assert_eq!(s.cpu().pc(), 0x0800_0058);
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 11);

    let mut masked = machine();
    masked.bus_mut().load_flash(0x40, &0xdf00u16.to_le_bytes());
    masked.cpu_mut().primask = true;
    assert!(masked.step_one());
    assert_eq!(masked.snapshot().scs.icsr & 0x1ff, 3);
    assert_ne!(masked.snapshot().scs.hfsr & (1 << 30), 0);
}

#[test]
fn undefined_instruction_delivers_or_escalates_and_policy_halts() {
    use essiun_core::board::FaultPolicy;
    for (enabled, expected) in [(true, 6), (false, 3)] {
        let mut s = machine();
        s.bus_mut().load_flash(0x40, &0xde00u16.to_le_bytes());
        if enabled {
            s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
        }
        assert!(s.step_one());
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, expected);
        assert_ne!(s.snapshot().scs.cfsr & (1 << 16), 0);
        assert_eq!(s.snapshot().scs.hfsr & (1 << 30) != 0, !enabled);
    }
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0xde00u16.to_le_bytes());
    s.set_fault_policy(FaultPolicy::HaltBeforeDelivery);
    assert!(!s.step_one());
    assert!(s.halt_reason().unwrap().contains("CPU error"));
}

#[test]
fn unmapped_load_is_precise_busfault_and_real_unmodelled_peripheral_halts() {
    for (address, unmodelled) in [
        (0x6000_0000, false),
        (0x4000_3400, true),
        (0x5000_1000, true),
        (0x4002_6800, false),
    ] {
        let mut s = machine();
        s.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
        s.cpu_mut().r[1] = address;
        s.cpu_write32(0xe000_ed24, 1 << 17).unwrap();
        let running = s.step_one();
        if unmodelled {
            assert!(!running);
            assert!(s.halt_reason().unwrap().contains("unmodelled"));
        } else {
            assert!(running);
            assert_eq!(s.snapshot().scs.icsr & 0x1ff, 5);
            assert_eq!(s.snapshot().scs.cfsr & (1 << 15 | 1 << 9), 1 << 15 | 1 << 9);
            assert_eq!(s.snapshot().scs.bfar, address);
        }
    }
}

#[test]
fn unprivileged_ppb_read_is_precise_busfault() {
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
    s.cpu_mut().set_control(1);
    s.cpu_mut().r[1] = 0xe000_ed04;
    s.cpu_write32(0xe000_ed24, 1 << 17).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 5);
    assert_eq!(s.snapshot().scs.cfsr & (1 << 15 | 1 << 9), 1 << 15 | 1 << 9);
    assert_eq!(s.snapshot().scs.bfar, 0xe000_ed04);
}

#[test]
fn failed_stacking_derives_hardfault_and_latches_stkerr() {
    let mut s = machine();
    s.cpu_mut().set_sp_main(0x6000_0020);
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 3);
    assert_ne!(s.snapshot().scs.cfsr & (1 << 12), 0);
    assert_ne!(s.snapshot().scs.hfsr & (1 << 30), 0);
    assert_eq!(s.cpu().sp_main(), 0x6000_0000);
}

#[test]
fn enabled_busfault_from_failed_stacking_does_not_force_hardfault() {
    let mut s = machine();
    s.cpu_write32(0xe000_ed24, 1 << 17).unwrap();
    s.cpu_mut().set_sp_main(0x6000_0020);
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 5);
    assert_ne!(s.snapshot().scs.cfsr & (1 << 12), 0);
    assert_eq!(s.snapshot().scs.hfsr & (1 << 30), 0);
}

/// A bad stack pointer usually faults twice: the access itself, then the frame.
#[test]
fn fault_whose_own_frame_cannot_be_saved_is_still_taken() {
    for (enabled, expected) in [(true, 5), (false, 3)] {
        let mut s = machine();
        s.bus_mut().load_flash(0x40, &0x9000u16.to_le_bytes()); // str r0, [sp]
        s.cpu_mut().set_sp_main(0x6000_0020);
        if enabled {
            s.cpu_write32(0xe000_ed24, 1 << 17).unwrap();
        }
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, expected);
        assert_eq!(s.snapshot().scs.cfsr & 0x1200, 0x1200);
        assert_eq!(s.snapshot().scs.hfsr & (1 << 30) != 0, !enabled);
    }
}

#[test]
fn invalid_stacked_ipsr_on_handler_return_preserves_frame_and_faults() {
    let mut s = irq_machine();
    s.bus_mut().load_flash(6 * 4, &0x0800_0115u32.to_le_bytes());
    s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
    s.cpu_write32(0xe000_ed18, 0x0010_0000).unwrap();
    s.cpu_write32(0xe000_e400, 0x0000_4080).unwrap();
    s.cpu_write32(0xe000_e100, 3).unwrap();
    s.cpu_write32(0xe000_e200, 1).unwrap();
    assert!(s.step_one());
    s.cpu_write32(0xe000_e200, 2).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 17);
    let sp = s.cpu().sp_main();
    s.cpu_write32(sp + 28, 0x0100_0000).unwrap();
    s.cpu_mut().set_lr(0xffff_fff1);
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 6);
    assert_ne!(s.snapshot().scs.cfsr & (1 << 18), 0);
    assert_eq!(s.peek(sp + 28, 4), Some(0x0100_0000));
    assert_eq!(s.cpu().sp_main(), sp - 32);
    assert_eq!(s.peek(s.cpu().sp_main() + 20, 4), Some(0xffff_fff1));
}

#[test]
fn invalid_stacked_ipsr_on_thread_return_faults() {
    let mut s = machine();
    s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
    s.cpu_write32(0xe000_ed18, 0x0010_0000).unwrap();
    s.cpu_write32(0xe000_ed20, 0x0080_0000).unwrap();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    let sp = s.cpu().sp_main();
    s.cpu_write32(sp + 28, 0x0100_000e).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 6);
    assert_ne!(s.snapshot().scs.cfsr & (1 << 18), 0);
    assert_eq!(s.peek(sp + 28, 4), Some(0x0100_000e));
    assert_eq!(s.peek(s.cpu().sp_main() + 20, 4), Some(0xffff_fff9));
}

#[test]
fn nonbasethrdena_controls_thread_return_with_another_active_exception() {
    for enabled in [false, true] {
        let mut s = irq_machine();
        s.bus_mut().load_flash(6 * 4, &0x0800_0115u32.to_le_bytes());
        s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
        s.cpu_write32(0xe000_ed18, 0x0010_0000).unwrap();
        s.cpu_write32(0xe000_e400, 0x0000_4080).unwrap();
        if enabled {
            s.cpu_write32(0xe000_ed14, (1 << 9) | 1).unwrap();
        }
        s.cpu_write32(0xe000_e100, 3).unwrap();
        s.cpu_write32(0xe000_e200, 1).unwrap();
        assert!(s.step_one());
        s.cpu_write32(0xe000_e200, 2).unwrap();
        assert!(s.step_one());
        let sp = s.cpu().sp_main();
        s.cpu_write32(sp + 28, 0x0100_0000).unwrap();
        s.cpu_mut().set_lr(0xffff_fff9);
        assert!(s.step_one());
        if enabled {
            assert_eq!(s.snapshot().scs.icsr & 0x1ff, 0);
            assert_ne!(s.snapshot().scs.nvic_active[0] & 1, 0);
        } else {
            assert_eq!(s.snapshot().scs.icsr & 0x1ff, 6);
            assert_ne!(s.snapshot().scs.cfsr & (1 << 18), 0);
        }
    }
}

#[test]
fn basepri_max_only_strengthens_mask_and_blocks_preemption() {
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0xf380u16.to_le_bytes());
    s.bus_mut().load_flash(0x42, &0x8812u16.to_le_bytes());
    s.cpu_mut().basepri = 0x40;
    s.cpu_mut().r[0] = 0x80;
    assert!(s.step_one());
    assert_eq!(s.cpu().basepri, 0x40);
    s.cpu_mut().set_pc(0x0800_0040);
    s.cpu_mut().r[0] = 0x20;
    assert!(s.step_one());
    assert_eq!(s.cpu().basepri, 0x20);
    s.cpu_write32(0xe000_ed20, 0x0030_0000).unwrap();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    s.cpu_mut().set_pc(0x0800_0040);
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 0);
    s.cpu_write32(0xe000_ed04, 1 << 27).unwrap();
    s.cpu_mut().basepri = 0;
    s.cpu_mut().set_pc(0x0800_0040);
    s.cpu_mut().r[0] = 0x40;
    assert!(s.step_one());
    assert_eq!(s.cpu().basepri, 0x40);
}

#[test]
fn nmi_pending_survives_both_masks_and_clears_on_entry() {
    let mut s = irq_machine();
    s.bus_mut().load_flash(2 * 4, &0x0800_0115u32.to_le_bytes());
    s.cpu_mut().primask = true;
    s.cpu_mut().faultmask = true;
    s.cpu_write32(0xe000_ed04, 1 << 31).unwrap();
    assert_ne!(s.cpu_read32(0xe000_ed04).unwrap() & (1 << 31), 0);
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 2);
    assert_eq!(s.snapshot().scs.icsr & (1 << 31), 0);
}

#[test]
fn stkalign_padding_tracks_original_sp() {
    for offset in [0, 4] {
        let mut s = machine();
        let sp = s.cpu().sp_main();
        s.cpu_mut().set_sp_main(sp - offset);
        let original = s.cpu().sp_main();
        s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
        assert!(s.step_one());
        let frame = s.cpu().sp_main();
        assert_eq!(frame & 7, 0);
        assert_eq!(
            s.peek(frame + 28, 4).unwrap() & (1 << 9),
            if offset == 4 { 1 << 9 } else { 0 }
        );
        assert!(s.step_one());
        assert_eq!(s.cpu().sp_main(), original);
    }
}

#[test]
fn xn_fetch_is_memmanage_but_executable_unmapped_fetch_is_busfault() {
    for (address, expected, bit) in [
        (0x4000_0000, 4, 0),
        (0x5000_1000, 4, 0),
        (0xa000_0000, 4, 0),
        (0xe000_0000, 4, 0),
        (0x3000_0000, 5, 8),
    ] {
        let mut s = machine();
        s.bus_mut().load_flash(4 * 4, &0x0800_0051u32.to_le_bytes());
        s.cpu_write32(0xe000_ed24, (1 << 16) | (1 << 17)).unwrap();
        s.cpu_mut().set_pc(address);
        assert!(s.step_one(), "{:?}", s.halt_reason());
        assert_eq!(s.snapshot().scs.icsr & 0x1ff, expected);
        assert_ne!(s.snapshot().scs.cfsr & (1 << bit), 0);
        assert_eq!(s.snapshot().scs.cfsr & (1 << 7), 0);
    }
}

// System memory is executable silicon that is not modelled, so a fetch there
// must stop visibly instead of reporting a fault real hardware would not raise.
#[test]
fn fetch_from_unmodelled_executable_silicon_halts() {
    let mut s = machine();
    s.cpu_mut().set_pc(0x1fff_0000);
    assert!(!s.step_one());
    assert!(
        s.halt_reason().unwrap().contains("unmodelled silicon"),
        "{:?}",
        s.halt_reason()
    );
}

#[test]
fn busfault_address_uses_shared_mmfar_bfar_storage() {
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0x6808u16.to_le_bytes());
    s.cpu_mut().r[1] = 0x6000_0000;
    s.cpu_write32(0xe000_ed34, 0x1234).unwrap();
    s.cpu_write32(0xe000_ed24, 1 << 17).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu_read32(0xe000_ed34), Ok(0x6000_0000));
    assert_eq!(s.cpu_read32(0xe000_ed38), Ok(0x6000_0000));
    assert_eq!(s.snapshot().scs.cfsr & ((1 << 15) | (1 << 7)), 1 << 15);
}

#[test]
fn enabled_usagefault_is_not_forced_hardfault() {
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0xde00u16.to_le_bytes());
    s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 6);
    assert_eq!(s.snapshot().scs.hfsr & (1 << 30), 0);
}

#[test]
fn unstacking_fault_tail_chains_without_a_new_frame() {
    let mut s = machine();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    s.cpu_mut().set_sp_main(0x6000_0000);
    assert!(s.step_one());
    assert_eq!(s.cpu().sp_main(), 0x6000_0000);
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 3);
    assert_ne!(s.snapshot().scs.cfsr & (1 << 11), 0);
    assert_ne!(s.snapshot().scs.hfsr & (1 << 30), 0);
}

#[test]
fn fault_inside_hardfault_locks_up_with_pc() {
    let mut s = machine();
    s.bus_mut().load_flash(0x40, &0xde00u16.to_le_bytes());
    s.bus_mut().load_flash(0x50, &0xde00u16.to_le_bytes());
    assert!(s.step_one());
    assert!(!s.step_one());
    let reason = s.halt_reason().unwrap();
    assert!(
        reason.contains("lockup") && reason.contains("0x08000050"),
        "{reason}"
    );
    assert!(s.snapshot().lockup);
}

#[test]
fn svc_inside_equal_priority_irq_escalates_to_hardfault() {
    let mut s = irq_machine();
    s.bus_mut().load_flash(0x110, &0xdf00u16.to_le_bytes());
    s.bus_mut().load_flash(3 * 4, &0x0800_0115u32.to_le_bytes());
    s.cpu_write32(0xe000_e100, 1).unwrap();
    s.cpu_write32(0xe000_e200, 1).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 3);
    assert_ne!(s.snapshot().scs.hfsr & (1 << 30), 0);
}

#[test]
fn faultmask_blocks_irq_but_allows_nmi_and_survives_nmi_return() {
    let mut s = irq_machine();
    s.bus_mut().load_flash(2 * 4, &0x0800_0115u32.to_le_bytes());
    s.cpu_mut().faultmask = true;
    s.cpu_write32(0xe000_e100, 1).unwrap();
    s.cpu_write32(0xe000_e200, 1).unwrap();
    s.cpu_write32(0xe000_ed04, 1 << 31).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 2);
    assert!(s.cpu().faultmask);
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 0);
    assert!(s.cpu().faultmask);
    s.cpu_mut().faultmask = false;
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 16);
}

#[test]
fn basepri_holds_pendsv_until_host_lowers_it() {
    let mut s = machine();
    s.cpu_mut().basepri = 0x80;
    s.cpu_write32(0xe000_ed20, 0x0080_0000).unwrap();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0040);
    s.cpu_mut().basepri = 0;
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0062);
}

#[test]
fn msr_basepri_unmasks_pendsv_at_next_instruction_boundary() {
    let make = || {
        let mut s = machine();
        s.bus_mut().load_flash(0x40, &0xf380u16.to_le_bytes());
        s.bus_mut().load_flash(0x42, &0x8811u16.to_le_bytes());
        s.cpu_mut().basepri = 0x80;
        s.cpu_mut().r[0] = 0;
        s.cpu_write32(0xe000_ed20, 0x0080_0000).unwrap();
        s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
        s
    };
    let mut stepped = make();
    assert!(stepped.step_one());
    assert_eq!(stepped.cpu().basepri, 0);
    assert_eq!(stepped.cpu().pc(), 0x0800_0044);
    assert!(stepped.step_one());
    assert_eq!(stepped.cpu().pc(), 0x0800_0062);
    let mut batched = make();
    batched.run_until(Tick(2));
    assert_eq!(batched.snapshot(), stepped.snapshot());
}

fn irq_machine() -> Stm32f411System {
    let mut s = Stm32f411System::new(None);
    let mut image = [0xff; 0x120];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0101u32.to_le_bytes());
    image[0x40..0x44].copy_from_slice(&0x0800_0111u32.to_le_bytes());
    image[0x44..0x48].copy_from_slice(&0x0800_0115u32.to_le_bytes());
    image[0x100..0x102].copy_from_slice(&0xe7feu16.to_le_bytes());
    for (offset, imm) in [(0x110, 1u16), (0x114, 2u16)] {
        image[offset..offset + 2].copy_from_slice(&(0x2000 | imm).to_le_bytes());
        image[offset + 2..offset + 4].copy_from_slice(&0x4770u16.to_le_bytes());
    }
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    s
}

#[test]
fn svc_can_start_a_task_with_psp_exc_return() {
    let mut s = Stm32f411System::new(None);
    let mut image = [0xff; 0x120];
    image[..4].copy_from_slice(&0x2002_0000u32.to_le_bytes());
    image[4..8].copy_from_slice(&0x0800_0041u32.to_le_bytes());
    image[11 * 4..11 * 4 + 4].copy_from_slice(&0x0800_0081u32.to_le_bytes());
    image[0x40..0x42].copy_from_slice(&0xdf00u16.to_le_bytes());
    for (i, instruction) in [0x4804u16, 0xf380, 0x8809, 0x4a04, 0x4696, 0x4770]
        .iter()
        .enumerate()
    {
        image[0x80 + i * 2..0x82 + i * 2].copy_from_slice(&instruction.to_le_bytes());
    }
    image[0x94..0x98].copy_from_slice(&0x2000_1000u32.to_le_bytes());
    image[0x98..0x9c].copy_from_slice(&0xffff_fffdu32.to_le_bytes());
    image[0x100..0x102].copy_from_slice(&0xe7feu16.to_le_bytes());
    s.bus_mut().load_flash(0, &image);
    s.reset().unwrap();
    for (offset, value) in [(0, 7), (24, 0x0800_0100), (28, 0x0100_0000)] {
        s.cpu_write32(0x2000_1000 + offset, value).unwrap();
    }
    for _ in 0..6 {
        assert!(s.step_one(), "{:?}", s.halt_reason());
    }
    assert_eq!(s.cpu().pc(), 0x0800_0100);
    assert_eq!(s.cpu().r[0], 7);
    assert_eq!(s.cpu().sp_process(), 0x2000_1020);
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 0);
}

#[test]
fn lazy_extended_pendsv_frame_keeps_fp_context_on_return() {
    let mut s = machine();
    s.cpu_mut().set_control(4);
    s.cpu_mut().s[0] = 1.5f32.to_bits();
    s.cpu_mut().fpscr = 0x0100_0000;
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().lr(), 0xffff_ffe9);
    assert_eq!(s.cpu().sp_main(), 0x2001_ff98);
    assert_eq!(s.snapshot().scs.fpcar, 0x2001_ffb8);
    assert_ne!(s.snapshot().scs.fpccr & 1, 0);
    assert!(s.step_one());
    assert_eq!(s.cpu().sp_main(), 0x2002_0000);
    assert_eq!(s.cpu().control() & 4, 4);
    assert_eq!(s.cpu().s[0], 1.5f32.to_bits());
    assert_eq!(s.cpu().fpscr, 0x0100_0000);
    assert_eq!(s.snapshot().scs.fpccr & 1, 0);
}

#[test]
fn sram_vtor_and_failed_vector_read() {
    let mut s = machine();
    s.cpu_write32(0x2000_0000 + 14 * 4, 0x0800_0061).unwrap();
    s.cpu_write32(0xe000_ed08, 0x2000_0000).unwrap();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0062);

    let mut bad = machine();
    bad.cpu_write32(0xe000_ed08, 0x3000_0000).unwrap();
    bad.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(!bad.step_one());
    assert_ne!(bad.snapshot().scs.hfsr & 2, 0);
    assert!(bad.halt_reason().unwrap().contains("lockup"));
    assert_eq!(bad.current_tick(), Tick(0));
}

#[test]
fn irq_priority_and_tail_chain_keep_one_stack_frame() {
    let mut s = irq_machine();
    s.cpu_write32(0xe000_e100, 3).unwrap();
    s.cpu_write32(0xe000_e200, 3).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().r[0], 1);
    let frame_sp = s.cpu().sp_main();
    assert_eq!(frame_sp, 0x2001_ffe0);
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0114);
    assert_eq!(s.cpu().sp_main(), frame_sp);
    assert!(s.step_one());
    assert_eq!(s.cpu().r[0], 2);
    assert!(s.step_one());
    assert_eq!(s.cpu().sp_main(), 0x2002_0000);
    assert_eq!(s.cpu().pc(), 0x0800_0100);
}

#[test]
fn level_irq_repends_after_return_and_reserved_position_is_ignored() {
    let mut s = irq_machine();
    s.cpu_write32(0xe000_e100, 1 << 0 | 1 << 20).unwrap();
    s.cpu_write32(0xe000_e200, 1 << 20).unwrap();
    assert_eq!(s.snapshot().scs.nvic_pending[0] & (1 << 20), 0);
    s.scs_mut().nvic.set_line(0, true);
    assert!(s.step_one());
    assert!(s.step_one());
    assert_eq!(s.cpu().sp_main(), 0x2001_ffe0);
    assert_eq!(s.cpu().pc(), 0x0800_0110);
    s.scs_mut().nvic.set_line(0, false);
    assert!(s.step_one());
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0100);
}

#[test]
fn nested_priority_preempts_but_prigroup_subpriority_does_not() {
    let mut nested = irq_machine();
    nested.cpu_write32(0xe000_e100, 3).unwrap();
    nested.cpu_write32(0xe000_e400, 0x0000_2040).unwrap();
    nested.cpu_write32(0xe000_e200, 1).unwrap();
    assert!(nested.step_one());
    assert_eq!(nested.snapshot().scs.icsr & 0x1ff, 16);
    nested.cpu_write32(0xe000_e200, 2).unwrap();
    assert!(nested.step_one());
    assert_eq!(nested.snapshot().scs.icsr & 0x1ff, 17);
    assert_eq!(nested.cpu().sp_main(), 0x2001_ffc0);
    assert!(nested.step_one());
    assert_eq!(nested.snapshot().scs.icsr & 0x1ff, 16);
    assert_eq!(nested.cpu().sp_main(), 0x2001_ffe0);

    let mut grouped = irq_machine();
    grouped.cpu_write32(0xe000_ed0c, 0x05fa_0400).unwrap();
    grouped.cpu_write32(0xe000_e100, 3).unwrap();
    grouped.cpu_write32(0xe000_e400, 0x0000_2030).unwrap();
    grouped.cpu_write32(0xe000_e200, 1).unwrap();
    assert!(grouped.step_one());
    grouped.cpu_write32(0xe000_e200, 2).unwrap();
    assert!(grouped.step_one());
    assert_eq!(grouped.snapshot().scs.icsr & 0x1ff, 17);
    assert_eq!(grouped.cpu().sp_main(), 0x2001_ffe0);
}

#[test]
fn invalid_exc_return_fault_stacks_handler_instruction_pc() {
    let mut s = irq_machine();
    s.bus_mut().load_flash(0x110, &0x4710u16.to_le_bytes());
    s.bus_mut().load_flash(6 * 4, &0x0800_0115u32.to_le_bytes());
    s.cpu_mut().r[2] = 0xffff_fff5;
    s.cpu_write32(0xe000_ed24, 1 << 18).unwrap();
    s.cpu_write32(0xe000_e400, 0x0000_0080).unwrap();
    s.cpu_write32(0xe000_e100, 1).unwrap();
    s.cpu_write32(0xe000_e200, 1).unwrap();
    assert!(s.step_one());
    assert_eq!(s.snapshot().scs.icsr & 0x1ff, 6);
    assert_ne!(s.snapshot().scs.cfsr & (1 << 18), 0);
    assert_eq!(s.peek(s.cpu().sp_main() + 24, 4), Some(0x0800_0110));
}

#[test]
fn pendsv_is_taken_at_next_boundary_and_returns() {
    let mut s = machine();
    s.cpu_write32(0xe000_ed04, 1 << 28).unwrap();
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0062);
    assert_eq!(s.cpu().r[0], 1);
    assert_eq!(s.current_tick(), Tick(1));
    assert!(s.step_one());
    assert_eq!(s.cpu().pc(), 0x0800_0040);
    assert_eq!(s.cpu().sp_main(), 0x2002_0000);
}

#[test]
fn systick_matches_every_chunk_size() {
    fn run(chunk: u64) -> (essiun_stm32f411::snapshot::Stm32f411Snapshot, u32) {
        let mut s = machine();
        s.cpu_write32(0xe000_e014, 7).unwrap();
        s.cpu_write32(0xe000_e010, 7).unwrap();
        while s.current_tick().0 < 79 && !s.is_halted() {
            s.run_until(Tick((s.current_tick().0 + chunk).min(79)));
        }
        let count = s.peek(0x2000_0000, 4).unwrap();
        (s.snapshot(), count)
    }
    let reference = run(1);
    assert_eq!(reference.1, 9, "reference={reference:?}");
    let mut stepped = machine();
    stepped.cpu_write32(0xe000_e014, 7).unwrap();
    stepped.cpu_write32(0xe000_e010, 7).unwrap();
    for _ in 0..79 {
        assert!(stepped.step_one());
    }
    assert_eq!(
        (stepped.snapshot(), stepped.peek(0x2000_0000, 4).unwrap()),
        reference
    );
    for chunk in [2, 3, 7, 1000] {
        assert_eq!(run(chunk), reference, "chunk={chunk}");
    }
}
