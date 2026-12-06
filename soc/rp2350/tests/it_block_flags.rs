//! 16-bit Thumb data-processing instructions inside an IT block.
//!
//! ARMv7-M / ARMv8-M: most 16-bit data-processing encodings decode with
//! `setflags = !InITBlock()` (ARMv8-M ARM DDI0553, C2.4 per-instruction
//! pseudocode; e.g. ADD (immediate) T2, AND (register) T1, LSL (immediate)
//! T1, MOV (immediate) T1, MUL T1, RSB (immediate) T1). Outside an IT block
//! `adds r6, #1` sets NZCV; inside one the same halfword is the
//! non-flag-setting `addeq r6, #1`. CMP / CMN / TST always set flags, and
//! the 32-bit forms use their explicit S bit regardless of the IT state.
//!
//! These are Rust tests rather than TOML fixtures because an IT block
//! spans several instructions and the fixture format is single-instruction
//! (and pins ITSTATE = 0).

use essiun_core::bus::MockBus;
use essiun_rp2350::cpu::execute::execute_one;
use essiun_rp2350::cpu::state::{Apsr, CpuState, Registers};

const BASE: u32 = 0x2000_0000;
const IT_EQ: u16 = 0xBF08;
const ITE_EQ: u16 = 0xBF0C;

/// Z set (so EQ holds), everything else clear.
const INIT_FLAGS: Apsr = Apsr {
    n: false,
    z: true,
    c: false,
    v: false,
    q: false,
    ge: 0,
    _profile: std::marker::PhantomData,
};

fn machine(code: &[u16], regs: [u32; 8]) -> (CpuState, MockBus) {
    let mut bus = MockBus::new(BASE, 0x1000);
    for (i, hw) in code.iter().enumerate() {
        bus.load(BASE + 2 * i as u32, &hw.to_le_bytes());
    }
    let mut state = CpuState {
        reg: {
            let mut reg = Registers::default();
            reg.set_sp_main(BASE + 0x1000);
            reg.set_pc(BASE);
            reg
        },
        ..Default::default()
    };
    state.reg.r[..8].copy_from_slice(&regs);
    state.reg.apsr = INIT_FLAGS;
    (state, bus)
}

fn run(code: &[u16], regs: [u32; 8], steps: usize) -> CpuState {
    let (mut state, mut bus) = machine(code, regs);
    for _ in 0..steps {
        execute_one(&mut state, &mut bus, &()).expect("execute_one");
    }
    state
}

/// (mnemonic, 16-bit encoding, r0, r1, r2). Every one of these is a
/// `setflags = !InITBlock()` encoding; the inputs give a non-zero result so
/// that, outside an IT block, at least Z changes from `INIT_FLAGS`.
const NON_FLAG_SETTING_IN_IT: &[(&str, u16, u32, u32, u32)] = &[
    ("LSL (imm) r0, r1, #1", 0x0048, 0, 0x8000_0001, 0),
    ("LSR (imm) r0, r1, #1", 0x0848, 0, 3, 0),
    ("ASR (imm) r0, r1, #1", 0x1048, 0, 0x8000_0003, 0),
    ("ADD (reg) r0, r1, r2", 0x1888, 0, 1, 2),
    ("SUB (reg) r0, r1, r2", 0x1A88, 0, 5, 2),
    ("ADD (imm3) r0, r1, #1", 0x1C48, 0, 1, 0),
    ("SUB (imm3) r0, r1, #1", 0x1E48, 0, 5, 0),
    ("MOV (imm) r0, #5", 0x2005, 0, 0, 0),
    ("ADD (imm8) r0, #1", 0x3001, 5, 0, 0),
    ("SUB (imm8) r0, #1", 0x3801, 5, 0, 0),
    ("AND r0, r1", 0x4008, 0xF0, 0xFF, 0),
    ("EOR r0, r1", 0x4048, 0xF0, 0x0F, 0),
    ("LSL (reg) r0, r1", 0x4088, 0x8000_0001, 1, 0),
    ("LSR (reg) r0, r1", 0x40C8, 3, 1, 0),
    ("ASR (reg) r0, r1", 0x4108, 0x8000_0003, 1, 0),
    ("ADC r0, r1", 0x4148, 1, 2, 0),
    ("SBC r0, r1", 0x4188, 5, 2, 0),
    ("ROR r0, r1", 0x41C8, 3, 1, 0),
    ("RSB r0, r1, #0", 0x4248, 0, 5, 0),
    ("ORR r0, r1", 0x4308, 0xF0, 0x0F, 0),
    ("MUL r0, r1, r0", 0x4348, 3, 5, 0),
    ("BIC r0, r1", 0x4388, 0xFF, 0x0F, 0),
    ("MVN r0, r1", 0x43C8, 0, 0, 0),
];

#[test]
fn outside_it_block_16bit_data_processing_sets_flags() {
    for &(name, insn, r0, r1, r2) in NON_FLAG_SETTING_IN_IT {
        let s = run(&[insn], [r0, r1, r2, 0, 0, 0, 0, 0], 1);
        assert_ne!(s.reg.apsr, INIT_FLAGS, "{name}: flags must update");
        assert_eq!(s.reg.pc(), BASE + 2, "{name}");
    }
}

#[test]
fn inside_it_block_16bit_data_processing_leaves_flags_alone() {
    for &(name, insn, r0, r1, r2) in NON_FLAG_SETTING_IN_IT {
        let regs = [r0, r1, r2, 0, 0, 0, 0, 0];
        let outside = run(&[insn], regs, 1);
        let inside = run(&[IT_EQ, insn], regs, 2);
        // Same data result as the flag-setting form ...
        assert_eq!(inside.reg.r[..13], outside.reg.r[..13], "{name}: result");
        // ... but APSR untouched (C included, for the shifts).
        assert_eq!(inside.reg.apsr, INIT_FLAGS, "{name}: flags must not update");
        assert_eq!(inside.reg.pc(), BASE + 4, "{name}");
        assert_eq!(inside.reg.it_state, 0, "{name}");
    }
}

#[test]
fn inside_it_block_skipped_instruction_changes_nothing() {
    for &(name, insn, r0, r1, r2) in NON_FLAG_SETTING_IN_IT {
        let regs = [r0, r1, r2, 0, 0, 0, 0, 0];
        // IT NE with Z=1: the instruction is skipped.
        let s = run(&[0xBF18, insn], regs, 2);
        assert_eq!(&s.reg.r[..8], &regs, "{name}");
        assert_eq!(s.reg.apsr, INIT_FLAGS, "{name}");
    }
}

/// The reported miscompile: `cmp r1, r0 ; ite eq ; adds r6, #1 ; movs r6, #0`
/// (0x4281 0xBF0C 0x3601 0x2600). With r1 == r0 the EQ arm (`addeq`) runs
/// and must not clear Z, so the NE arm (`movne r6, #0`) is skipped.
#[test]
fn ite_eq_conditional_increment_takes_only_the_then_arm() {
    let code = [0x4281, ITE_EQ, 0x3601, 0x2600];
    let s = run(&code, [7, 7, 0, 0, 0, 0, 5, 0], 4);
    assert_eq!(s.reg.r[6], 6, "addeq ran, movne skipped");
    assert!(s.reg.apsr.z, "Z from the CMP survives the IT block");
    assert_eq!(s.reg.pc(), BASE + 8);
    assert_eq!(s.reg.it_state, 0);

    // r1 != r0: the else arm runs.
    let s = run(&code, [7, 8, 0, 0, 0, 0, 5, 0], 4);
    assert_eq!(s.reg.r[6], 0, "addeq skipped, movne ran");
    assert!(!s.reg.apsr.z);
}

/// Every instruction of a multi-instruction block is conditional on the
/// flags the IT saw; a non-flag-setting arithmetic op in the middle must
/// not change which later instructions run.
#[test]
fn ittt_ne_chain_of_16bit_ops_all_execute() {
    // ITTT NE ; subne r0, #1 (0x3801) ; subne r0, #1 ; movne r1, #9 (0x2109)
    let code = [0xBF1E, 0x3801, 0x3801, 0x2109];
    let (mut s, mut bus) = machine(&code, [2, 0, 0, 0, 0, 0, 0, 0]);
    s.reg.apsr.z = false; // NE holds
    for _ in 0..4 {
        execute_one(&mut s, &mut bus, &()).unwrap();
    }
    // With flag-setting SUBs the second one would reach 0 and set Z,
    // skipping the MOV.
    assert_eq!(s.reg.r[0], 0);
    assert_eq!(s.reg.r[1], 9);
    assert!(!s.reg.apsr.z);
}

/// CMP / CMN / TST (16-bit) always set flags, inside an IT block too.
#[test]
fn compares_set_flags_inside_it_block() {
    let cases: &[(&str, u16, [u32; 8])] = &[
        ("CMP r0, #1", 0x2801, [5, 0, 0, 0, 0, 0, 0, 0]),
        ("CMP r0, r1", 0x4288, [5, 1, 0, 0, 0, 0, 0, 0]),
        ("CMN r0, r1", 0x42C8, [5, 1, 0, 0, 0, 0, 0, 0]),
        ("TST r0, r1", 0x4208, [0x80, 0x80, 0, 0, 0, 0, 0, 0]),
    ];
    for &(name, insn, regs) in cases {
        let outside = run(&[insn], regs, 1);
        let inside = run(&[IT_EQ, insn], regs, 2);
        assert!(!inside.reg.apsr.z, "{name}: Z cleared inside IT");
        assert_eq!(inside.reg.apsr, outside.reg.apsr, "{name}");
    }
    // CMP (register, high): CMP r8, r1 = 0x4588.
    let (mut s, mut bus) = machine(&[IT_EQ, 0x4588], [0, 1, 0, 0, 0, 0, 0, 0]);
    s.write_reg(8, 5);
    execute_one(&mut s, &mut bus, &()).unwrap();
    execute_one(&mut s, &mut bus, &()).unwrap();
    assert!(!s.reg.apsr.z && s.reg.apsr.c, "CMP r8, r1 inside IT");
}

/// 32-bit data-processing uses its explicit S bit, independent of IT.
#[test]
fn thumb32_explicit_s_bit_is_honoured_inside_it_block() {
    // ADDS.W r0, r1, #1 = F111 0001 (T3, S=1): sets flags inside IT.
    let s = run(&[IT_EQ, 0xF111, 0x0001], [0, 1, 0, 0, 0, 0, 0, 0], 2);
    assert_eq!(s.reg.r[0], 2);
    assert!(!s.reg.apsr.z, "ADDS.W sets flags inside IT");
    // ADD.W r0, r1, #1 = F101 0001 (T3, S=0): no flags, inside or outside.
    let s = run(&[0xF101, 0x0001], [0, 1, 0, 0, 0, 0, 0, 0], 1);
    assert_eq!(s.reg.r[0], 2);
    assert_eq!(s.reg.apsr, INIT_FLAGS);
}

/// Non-flag-setting 16-bit forms are unaffected (MOV/ADD high register,
/// ADD SP, extends).
#[test]
fn never_flag_setting_16bit_forms_stay_flag_free_outside_it() {
    // MOV r0, r1 (high form 0x4608), ADD r0, r1 (0x4408), UXTB r0, r1 (0xB2C8)
    for insn in [0x4608u16, 0x4408, 0xB2C8] {
        let s = run(&[insn], [0, 0, 0, 0, 0, 0, 0, 0], 1);
        assert_eq!(s.reg.apsr, INIT_FLAGS, "{insn:#06x}");
    }
}
