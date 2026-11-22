use essiun_core::debug::DebugTarget;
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
