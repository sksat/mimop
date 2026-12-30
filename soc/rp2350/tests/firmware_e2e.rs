//! End-to-end tests that build real Cortex-M33 firmware via arm-none-eabi
//! toolchain, load the ELF into a MockBus, and step the CPU until a marker
//! is written by the firmware. These verify that the decoder + executor
//! handle real compiler/assembler output, not just hand-crafted fixture
//! encodings.
//!
//! The test firmware lives in `tests/firmware/*.s` and links via
//! `minimal.ld` to a flat SRAM region at 0x20000000.

use mimop_core::bus::{BusAccessor, MockBus};
use mimop_rp2350::cpu::execute::execute_one;
use mimop_rp2350::cpu::state::{CpuState, Registers};
use object::LittleEndian;
use object::read::elf::{ElfFile32, FileHeader};
use object::{Object, ObjectSection};

const SRAM_BASE: u32 = 0x2000_0000;
const SRAM_SIZE: usize = 0x0004_0100; // >= marker address + 8 bytes
const RESULT_ADDR: u32 = 0x2003_FF00;
const DONE_MARKER_ADDR: u32 = 0x2003_FF04;
const DONE_MARKER_VALUE: u32 = 0xDEAD_BEEF;
const MAX_STEPS: usize = 10_000;

// Compile-time check: the marker slot must fit inside SRAM_SIZE.
const _: () = assert!((DONE_MARKER_ADDR - SRAM_BASE + 4) as usize <= SRAM_SIZE);

/// Load an ELF into a MockBus and return (entry_point, initial_sp).
///
/// This is a minimal loader for the tests — it only handles PT_LOAD
/// segments into the SRAM region. The full Rp2350System::load_elf will
/// arrive in Step R-2.
fn load_elf_into_bus(elf_data: &[u8], bus: &mut MockBus) -> (u32, u32) {
    let elf = ElfFile32::<LittleEndian>::parse(elf_data).expect("ELF parse");
    let header = elf.elf_header();
    let endian = LittleEndian;
    let segments = header
        .program_headers(endian, elf_data)
        .expect("program headers");

    let mut lowest_paddr: Option<u32> = None;

    for phdr in segments {
        if phdr.p_type.get(endian) != object::elf::PT_LOAD {
            continue;
        }
        let paddr = phdr.p_paddr.get(endian);
        let filesz = phdr.p_filesz.get(endian) as usize;
        let offset = phdr.p_offset.get(endian) as usize;
        if filesz == 0 {
            continue;
        }
        let data = &elf_data[offset..offset + filesz];
        bus.load(paddr, data);
        lowest_paddr = Some(lowest_paddr.map_or(paddr, |prev| prev.min(paddr)));
    }

    // Cortex-M reset sequence: read SP from word 0, reset vector from word 1.
    let vtor = lowest_paddr.expect("no PT_LOAD segments");
    let initial_sp = bus.read32(&(), vtor).expect("read SP");
    let reset_vector = bus.read32(&(), vtor + 4).expect("read reset vector");
    (reset_vector & !1, initial_sp)
}

/// Build firmware via testkit, load into a fresh MockBus, and run until the
/// done marker appears at `DONE_MARKER_ADDR`. Returns the 32-bit result
/// stored by the firmware at `RESULT_ADDR`. Panics on timeout or CPU error.
fn run_firmware(name: &str) -> Option<u32> {
    let elf = mimop_testkit::firmware::build_m33_asm(env!("CARGO_MANIFEST_DIR"), name)?;
    run_elf(&elf)
}

/// Same as `run_firmware` but builds a C + startup-assembly pair compiled
/// with `-O2` to exercise realistic GCC code generation.
fn run_firmware_c(name: &str) -> Option<u32> {
    let elf = mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), name)?;
    Some(run_elf(&elf).expect("C firmware did not produce a result"))
}

fn run_elf(elf: &[u8]) -> Option<u32> {
    let mut bus = MockBus::new(SRAM_BASE, SRAM_SIZE);
    let (entry, sp) = load_elf_into_bus(elf, &mut bus);

    let mut state = CpuState {
        reg: {
            let mut reg = Registers::default();
            reg.set_sp_main(sp);
            reg.set_pc(entry);
            reg
        },
        ..Default::default()
    };

    for step in 0..MAX_STEPS {
        // Check completion marker before stepping to avoid one extra loop
        // iteration when the firmware is already spinning in `halt`.
        if bus.read32(&(), DONE_MARKER_ADDR).unwrap_or(0) == DONE_MARKER_VALUE {
            return Some(bus.read32(&(), RESULT_ADDR).expect("read result"));
        }

        match execute_one(&mut state, &mut bus, &()) {
            Ok(()) => {}
            Err(e) => panic!("cpu error at step {step}, pc=0x{:08X}: {:?}", state.pc(), e),
        }
    }

    panic!(
        "firmware did not complete within {MAX_STEPS} steps (pc=0x{:08X})",
        state.pc()
    );
}

#[test]
fn fib_10_equals_55() {
    // Iterative fibonacci: exercises MOVW/MOVT, BL/BX, conditional branch,
    // loads/stores, and general Thumb-2 compiler output. fib(10) = 55.
    let Some(result) = run_firmware("fib") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    assert_eq!(result, 55);
}

#[test]
fn abs_sum_with_it_block() {
    // abs(-5) + abs(3) = 8. Exercises IT block conditional execution
    // with `it mi / negmi` patterns as emitted by the assembler.
    let Some(result) = run_firmware("abs_it") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    assert_eq!(result, 8);
}

#[test]
fn max_with_conditional_mov() {
    // max(17, 42) = 42. Exercises `cmp / it lt / movlt` — a one-instruction
    // IT block selecting between two registers.
    let Some(result) = run_firmware("max_ite") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    assert_eq!(result, 42);
}

#[test]
fn count_trailing_zeros_loop() {
    // count_zeros(0x80) = 7. Exercises AND.W (Thumb-2 modified immediate),
    // tight loop with CMP/BNE/BGE, LSRS, and function call/return.
    let Some(result) = run_firmware("count_zeros") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    assert_eq!(result, 7);
}

#[test]
fn array_index_with_shifted_register_add() {
    // arr[3] = 40. Exercises ADD.W Rd, Rn, Rm, LSL #2 (the canonical
    // GCC idiom for array indexing), plus LSL.W immediate (MOV.W with
    // shift) and CLZ — all Step 8 instructions.
    let Some(result) = run_firmware("array_index") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    assert_eq!(result, 40);
}

#[test]
fn sum_array_with_pre_indexed_ldr() {
    // sum({10, 20, 30, 40, 50}) = 150. Exercises Thumb-2 32-bit pre-indexed
    // LDR.W Rt, [Rn, #4]! — the canonical GCC -O2 idiom for array iteration.
    // Step 9 adds this encoding (T4 with P=1, U=1, W=1).
    let Some(result) = run_firmware("sum_array") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    assert_eq!(result, 150);
}

#[test]
fn sum_array_from_c_at_o2() {
    // Runs a C function compiled with -O2 — exercises the full GCC code
    // generator for Cortex-M33, including whatever loop structure GCC
    // chooses (typically pre-indexed LDR and shifted-register ADD).
    let Some(result) = run_firmware_c("sum_array_c") else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    assert_eq!(result, 150);
}

/// True for a 16-bit Thumb data-processing halfword whose flag setting is
/// `!InITBlock()` (shift/add/sub/mov immediate groups and the register
/// data-processing group minus TST/CMP/CMN).
fn is_it_sensitive_dp16(hw: u16) -> bool {
    match hw >> 10 {
        // 00xxxx: shift (imm), add/sub, MOV/CMP/ADD/SUB (imm8) — minus CMP imm8.
        0b000000..=0b001111 => hw >> 11 != 0b00101,
        // 010000: data processing (register) — minus TST(8)/CMP(10)/CMN(11).
        0b010000 => !matches!((hw >> 6) & 0xF, 8 | 10 | 11),
        _ => false,
    }
}

#[test]
fn it_block_16bit_ops_do_not_set_flags_from_c_at_o2() {
    // GCC -O2 puts 16-bit "flag-setting" encodings (addeq / neglt / subcc)
    // in the then-arm of an ITE whose else-arm is still conditional on the
    // original compare; they must not update NZCV inside the IT block.
    let Some(elf) = mimop_testkit::firmware::build_m33_c(env!("CARGO_MANIFEST_DIR"), "it_cond_c")
    else {
        mimop_testkit::toolchain::require_toolchain_or_skip("arm-none-eabi toolchain unavailable");
        return;
    };
    // Guard: the compiler really emitted IT + an IT-sensitive 16-bit DP op
    // (otherwise this test would not exercise the rule).
    let elf_file = ElfFile32::<LittleEndian>::parse(elf.as_slice()).expect("ELF parse");
    let text = elf_file.section_by_name(".text").expect(".text");
    let code = text.data().expect(".text data");
    let hws: Vec<u16> = code
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let it_then_dp = hws
        .windows(2)
        .filter(|w| w[0] & 0xFF00 == 0xBF00 && w[0] & 0xF != 0 && is_it_sensitive_dp16(w[1]))
        .count();
    assert!(
        it_then_dp >= 3,
        "expected GCC to emit IT + 16-bit data-processing ops, found {it_then_dp}"
    );

    let result = run_elf(&elf).expect("C firmware did not produce a result");
    assert_eq!(result, 0x7F, "pass mask (bit n = check n in it_cond_c.c)");
}
