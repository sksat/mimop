use essiun_core::debug::DebugTarget;
use essiun_core::state::SaveState;
use essiun_core::time::Tick;
use essiun_rp2040::bus::WriteKind;
use essiun_rp2040::system::Rp2040System;

const CODE: u32 = 0x2000_0000;

fn system(code: &[u16]) -> Rp2040System {
    let mut sys = Rp2040System::new();
    for (i, insn) in code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(CODE + 2 * i as u32, &insn.to_le_bytes());
    }
    sys.core0.cpu.pc = CODE;
    sys.core0.cpu.sp_main = 0x2004_2000;
    sys
}

#[test]
fn cpu_store_rewrites_cached_instruction_step_one() {
    // MOVS r0,#1; STRH r1,[r2]; B back to MOVS.
    let mut sys = system(&[0x2001, 0x8011, 0xe7fc]);
    sys.core0.cpu.r[1] = 0x2002; // MOVS r0,#2
    sys.core0.cpu.r[2] = CODE;
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0], 1);
    sys.step_one();
    sys.step_one();
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0], 2);
}

#[test]
fn cpu_store_rewrites_next_instruction_run_until() {
    let mut sys = system(&[0x8011, 0x2001, 0xe7fe]);
    sys.core0.cpu.r[1] = 0x2002;
    sys.core0.cpu.r[2] = CODE + 2;
    sys.run_until(Tick(2));
    assert_eq!(sys.core0.cpu.r[0], 2);
}

#[test]
fn cpu_store_rewrites_its_own_first_execution() {
    let mut sys = system(&[0x8011, 0xe7fd]); // STRH r1,[r2]; branch back
    sys.core0.cpu.r[1] = 0x2002; // MOVS r0,#2
    sys.core0.cpu.r[2] = CODE;
    sys.step_one();
    sys.step_one();
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0], 2);
}

#[test]
fn raw_poke_and_debug_write_invalidate_cached_code() {
    let mut sys = system(&[0x2001, 0xe7fd]);
    sys.step_one();
    sys.step_one();
    sys.bus.sram_mut().load(CODE, &0x2002u16.to_le_bytes());
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0], 2);
    sys.step_one();
    assert_eq!(sys.write_memory(CODE, &0x2003u16.to_le_bytes()), 2);
    sys.step_one();
    assert_eq!(sys.core0.cpu.r[0], 3);
}

#[test]
fn stack_writes_do_not_flush_code_cache() {
    // PUSH {r0}; POP {r0}; B back. Stack and code occupy separate lines.
    let mut sys = system(&[0xb401, 0xbc01, 0xe7fc]);
    sys.step_one(); // consumes loader dirty flag
    let before = sys.code_cache_flushes();
    for _ in 0..30 {
        sys.step_one();
    }
    assert_eq!(sys.code_cache_flushes(), before);
}

#[test]
fn dma_rewrites_cached_code() {
    let mut sys = system(&[0x2001, 0xe7fd]);
    sys.bus
        .sram_mut()
        .load(CODE + 0x100, &0x2002u16.to_le_bytes());
    sys.dma.write_reg(0x00, CODE + 0x100, WriteKind::Normal);
    sys.dma.write_reg(0x04, CODE, WriteKind::Normal);
    sys.dma.write_reg(0x08, 1, WriteKind::Normal);
    sys.dma
        .write_reg(0x0c, 1 | (1 << 2) | (0x3f << 15), WriteKind::Normal);
    sys.step_one(); // CPU caches old instruction, DMA writes replacement in tick tail.
    sys.step_one(); // branch back
    sys.step_one(); // fetch replacement
    assert_eq!(sys.core0.cpu.r[0], 2);
}

fn load(sys: &mut Rp2040System, address: u32, code: &[u16]) {
    for (i, hw) in code.iter().enumerate() {
        sys.bus
            .sram_mut()
            .load(address + 2 * i as u32, &hw.to_le_bytes());
    }
}

fn both_paths(make: impl Fn() -> Rp2040System, ticks: u64, check: impl Fn(&Rp2040System)) {
    let mut reference = None;
    for batched in [false, true] {
        let mut sys = make();
        if batched {
            sys.run_until(Tick(ticks));
        } else {
            for _ in sys.current_tick.0..ticks {
                sys.step_one();
            }
        }
        check(&sys);
        let state = (sys.save_state().unwrap(), sys.core0.cpu.r, sys.core1.cpu.r);
        if let Some(expected) = &reference {
            assert!(
                expected == &state,
                "batched state differs from single stepping"
            );
        } else {
            reference = Some(state);
        }
    }
}

#[test]
fn exception_stack_rewrites_cached_code() {
    const TARGET: u32 = CODE + 0x100;
    const ALIAS: u32 = TARGET + 2 * essiun_cortex_m::v6m::decode_cache::ENTRIES as u32;
    for evict in [false, true] {
        both_paths(
            || {
                let mut sys = system(&[
                    0x47a8,
                    if evict { 0x47b0 } else { 0xbf00 },
                    0xbf20,
                    0x47a8,
                    0xe7fe,
                ]);
                sys.core0.clear_event(); // ROM's power-on zero set the first WFE event.
                load(&mut sys, TARGET, &[0x2401, 0x4770]); // MOVS r4,#1; BX LR
                load(&mut sys, ALIAS, &[0xbf00, 0x4770]); // same cache index
                load(&mut sys, 0x2000_0300, &[0x6011, 0x4770]); // acknowledge; BX LR
                sys.bus
                    .sram_mut()
                    .load(0x2000_1040, &0x2000_0301u32.to_le_bytes());
                sys.core0.cpu.sp_main = TARGET + 32;
                sys.core0.cpu.r[0] = 0x4770_2402;
                sys.core0.cpu.r[1] = 1;
                sys.core0.cpu.r[2] = 0x4005_4034;
                sys.core0.cpu.r[5] = TARGET | 1;
                sys.core0.cpu.r[6] = ALIAS | 1;
                sys.core0.scs.nvic.write_reg(0xE000_ED08, 0x2000_1000);
                sys.core0.scs.nvic.write_reg(0xE000_E100, 1);
                sys.periph.timer.write(Tick(0), 0x38, 1);
                sys.periph.timer.write(Tick(0), 0x10, 1);
                sys
            },
            500,
            |sys| assert_eq!(sys.core0.cpu.r[4], 2, "evict={evict}"),
        );
    }
}

#[test]
fn cross_core_rewrites_cached_code_both_directions() {
    for writer_core1 in [false, true] {
        both_paths(
            || {
                let mut sys = system(&[]);
                let target = if writer_core1 { CODE } else { 0x2000_0400 };
                let writer = if writer_core1 { 0x2000_0400 } else { CODE };
                load(&mut sys, target, &[0x2001, 0xe7fd]); // MOVS r0,#1; B back
                load(
                    &mut sys,
                    writer,
                    &[0xbf00, 0xbf00, 0xbf00, 0xbf00, 0x8011, 0xe7fe],
                );
                sys.core0.cpu.pc = CODE;
                sys.launch_core1(0x2000_0400, 0x2004_1000, 0x1000_0000);
                let writer_cpu = if writer_core1 {
                    &mut sys.core1.cpu
                } else {
                    &mut sys.core0.cpu
                };
                writer_cpu.r[1] = 0x2002;
                writer_cpu.r[2] = target;
                sys
            },
            30,
            |sys| {
                let observed = if writer_core1 {
                    sys.core0.cpu.r[0]
                } else {
                    sys.core1.cpu.r[0]
                };
                assert_eq!(observed, 2, "writer_core1={writer_core1}");
            },
        );
    }
}

#[test]
fn bl_second_halfword_in_same_or_next_line() {
    for offset in [0x1c, 0x1e] {
        both_paths(
            || {
                let mut sys = system(&[]);
                let pc = CODE + offset;
                sys.core0.cpu.pc = pc;
                load(&mut sys, pc, &[0xf000, 0xf80f]);
                load(&mut sys, pc + 0x22, &[0x8011, 0xe7ec]);
                load(&mut sys, pc + 0x32, &[0x2401, 0xe7fe]);
                sys.core0.cpu.r[1] = 0xf817;
                sys.core0.cpu.r[2] = pc + 2;
                sys
            },
            30,
            |sys| assert_eq!(sys.core0.cpu.r[4], 1),
        );
    }
}

#[test]
fn repeated_patch_requires_remarking() {
    both_paths(
        || {
            let mut sys = system(&[0x2001, 0x8011, 0x3101, 0xe7fb]);
            sys.core0.cpu.r[1] = 0x2002;
            sys.core0.cpu.r[2] = CODE;
            sys
        },
        9,
        |sys| assert_eq!(sys.core0.cpu.r[0], 3),
    );
}

#[test]
fn dma_replaces_three_cached_lines() {
    both_paths(
        || {
            let mut sys = system(&[0x3001; 48]);
            load(&mut sys, CODE + 96, &[0xbf00; 48]);
            load(&mut sys, CODE + 192, &[0xe79e]);
            load(&mut sys, CODE + 256, &[0x3002; 48]);
            for _ in 0..48 {
                sys.step_one();
            }
            assert_eq!(sys.core0.cpu.r[0], 48);
            sys.dma.write_reg(0, CODE + 256, WriteKind::Normal);
            sys.dma.write_reg(4, CODE, WriteKind::Normal);
            sys.dma.write_reg(8, 24, WriteKind::Normal);
            sys.dma
                .write_reg(12, 1 | (2 << 2) | (3 << 4) | (63 << 15), WriteKind::Normal);
            sys
        },
        148,
        |sys| assert_eq!(sys.core0.cpu.r[0], 144),
    );
}

#[test]
fn push_and_stm_rewrite_cached_code_in_fused_loop() {
    for push in [true, false] {
        both_paths(
            || {
                let mut sys = system(&[]);
                load(
                    &mut sys,
                    CODE + 0xfe,
                    &[
                        if push { 0xb401 } else { 0xc201 },
                        0x2401,
                        0xbf00,
                        if push { 0xb001 } else { 0x3a04 },
                        0x3001,
                        0xe7f9,
                    ],
                );
                sys.core0.cpu.pc = CODE + 0xfe;
                sys.core0.cpu.r[0] = 0xbf00_2401;
                sys.core0.cpu.r[2] = CODE + 0x100;
                sys.core0.cpu.sp_main = CODE + 0x104;
                sys
            },
            8,
            |sys| assert_eq!(sys.core0.cpu.r[4], 2, "push={push}"),
        );
    }
}

#[test]
fn cpu1_partial_stm_rollback_still_invalidates_core0() {
    both_paths(
        || {
            let mut sys = system(&[0x3301, 0x6032, 0xe7fc]); // ADDS r3,#1; STR r2,[r6]; B back
            load(&mut sys, CODE + 0x400, &[0xbf00, 0xc022, 0xe7fe]); // NOP; STMIA r0!,{r1,r5}; B .
            sys.launch_core1(CODE + 0x400, 0x2004_1000, 0x1000_0000);
            sys.core0.cpu.r[6] = CODE + 0x2004; // bank 1, matching STM word 1
            sys.core1.cpu.r[0] = CODE;
            sys.core1.cpu.r[1] = 0x6032_3401; // ADDS r4,#1, preserving following STR
            sys.core1.cpu.r[5] = 0xe7fc;
            sys
        },
        20,
        |sys| {
            assert!(sys.bus.contention_count() > 0);
            assert!(sys.core0.cpu.r[4] > 0);
        },
    );
}

#[test]
fn store_patches_cached_instruction_eight_kib_ahead() {
    const TARGET: usize = 4096;
    // Successive laps require a fresh MOVS immediate even when both PCs stay resident.
    let mut code = vec![0xbf00; TARGET];
    code[0] = 0x8011;
    code.extend([0x2000, 0x3101, 0x4718]);
    both_paths(
        || {
            let mut sys = system(&code);
            sys.core0.cpu.r[1] = 0x2001;
            sys.core0.cpu.r[2] = CODE + 2 * TARGET as u32;
            sys.core0.cpu.r[3] = CODE | 1;
            sys
        },
        3 * code.len() as u64,
        |sys| assert_eq!(sys.core0.cpu.r[0], 3),
    );
}
