//! Thumb-32 integer ISA completion (Phase R-4): behaviour that a
//! single-instruction TOML fixture cannot express — multi-instruction
//! exclusive-monitor sequences, IT-block conditional execution of the new
//! 32-bit forms, faulting interworking loads, and the decoder's refusal of
//! UNPREDICTABLE / DSP encodings. Single-instruction semantics live in
//! `tests/fixtures/cpu_spec_pending/*.toml` (run by `cpu_exec.rs`).
//!
//! All encodings were produced with `arm-none-eabi-as -mcpu=cortex-m33`.

use essiun_core::bus::{BusError, MockBus};
use essiun_rp2350::cpu::decode::{DecodedInsn, decode};
use essiun_rp2350::cpu::execute::{CpuError, execute_one};
use essiun_rp2350::cpu::state::{CpuState, ExclusiveTag, Registers};

const BASE: u32 = 0x2000_0000;
const DATA: u32 = 0x2000_1000;

/// CPU at `BASE` with `halfwords` loaded there, R0 = DATA.
fn setup(halfwords: &[u16]) -> (CpuState, MockBus) {
    let mut bus = MockBus::new(BASE, 0x4_2000);
    for (i, hw) in halfwords.iter().enumerate() {
        bus.load(BASE + 2 * i as u32, &hw.to_le_bytes());
    }
    let mut state = CpuState {
        reg: Registers {
            pc: BASE,
            sp_main: 0x2004_0000,
            ..Default::default()
        },
        ..Default::default()
    };
    state.r[0] = DATA;
    (state, bus)
}

fn step(state: &mut CpuState, bus: &mut MockBus) {
    execute_one(state, bus, &()).expect("instruction executes");
}

fn word(bus: &mut MockBus, addr: u32) -> u32 {
    u32::from_le_bytes(bus.peek(addr, 4).try_into().unwrap())
}

const LDREX_R1_R0: [u16; 2] = [0xE850, 0x1F00];
const STREX_R2_R1_R0: [u16; 2] = [0xE840, 0x1200];
const CLREX: [u16; 2] = [0xF3BF, 0x8F2F];

fn stream(parts: &[&[u16]]) -> Vec<u16> {
    parts.iter().flat_map(|p| p.iter().copied()).collect()
}

// --- Exclusive monitor ---------------------------------------------------

#[test]
fn ldrex_then_strex_succeeds_once() {
    let (mut s, mut bus) = setup(&stream(&[&LDREX_R1_R0, &STREX_R2_R1_R0, &STREX_R2_R1_R0]));
    bus.load(DATA, &41u32.to_le_bytes());

    step(&mut s, &mut bus); // LDREX
    assert_eq!(s.r[1], 41);
    assert_eq!(
        s.local_monitor,
        Some(ExclusiveTag {
            addr: DATA,
            size: 4
        })
    );

    s.r[1] = 42;
    step(&mut s, &mut bus); // STREX: pass
    assert_eq!(s.r[2], 0, "STREX reports success");
    assert_eq!(word(&mut bus, DATA), 42);
    assert_eq!(s.local_monitor, None, "STREX returns the monitor to Open");
    assert_eq!(
        s.exclusive_committed,
        Some(ExclusiveTag {
            addr: DATA,
            size: 4
        })
    );

    s.r[1] = 99;
    step(&mut s, &mut bus); // second STREX: fail
    assert_eq!(s.r[2], 1);
    assert_eq!(word(&mut bus, DATA), 42, "failed STREX does not write");
}

#[test]
fn clrex_makes_the_following_strex_fail() {
    let (mut s, mut bus) = setup(&stream(&[&LDREX_R1_R0, &CLREX, &STREX_R2_R1_R0]));
    bus.load(DATA, &7u32.to_le_bytes());
    step(&mut s, &mut bus);
    step(&mut s, &mut bus);
    assert_eq!(s.local_monitor, None);
    s.r[1] = 8;
    step(&mut s, &mut bus);
    assert_eq!(s.r[2], 1);
    assert_eq!(word(&mut bus, DATA), 7);
}

#[test]
fn strex_to_a_different_address_fails() {
    // LDREX R1, [R0, #8] ; STREX R2, R1, [R0]
    let (mut s, mut bus) = setup(&stream(&[&[0xE850, 0x1F02], &STREX_R2_R1_R0]));
    step(&mut s, &mut bus);
    step(&mut s, &mut bus);
    assert_eq!(s.r[2], 1);
    assert_eq!(
        s.local_monitor, None,
        "a failing STREX also clears the monitor"
    );
}

#[test]
fn strex_with_a_different_size_fails() {
    // LDREXB R1, [R0] ; STREX R2, R1, [R0]
    let (mut s, mut bus) = setup(&stream(&[&[0xE8D0, 0x1F4F], &STREX_R2_R1_R0]));
    step(&mut s, &mut bus);
    step(&mut s, &mut bus);
    assert_eq!(s.r[2], 1);
}

#[test]
fn byte_and_halfword_exclusives_pair_up() {
    // LDREXB R1,[R0] ; STREXB R2,R1,[R0] ; LDREXH R1,[R0] ; STREXH R2,R1,[R0]
    let (mut s, mut bus) = setup(&stream(&[
        &[0xE8D0, 0x1F4F],
        &[0xE8C0, 0x1F42],
        &[0xE8D0, 0x1F5F],
        &[0xE8C0, 0x1F52],
    ]));
    bus.load(DATA, &0xAABB_CCDDu32.to_le_bytes());
    step(&mut s, &mut bus);
    assert_eq!(s.r[1], 0xDD);
    s.r[1] = 0x11;
    step(&mut s, &mut bus);
    assert_eq!(s.r[2], 0);
    assert_eq!(word(&mut bus, DATA), 0xAABB_CC11);
    step(&mut s, &mut bus);
    assert_eq!(s.r[1], 0xCC11);
    s.r[1] = 0x2233;
    step(&mut s, &mut bus);
    assert_eq!(s.r[2], 0);
    assert_eq!(word(&mut bus, DATA), 0xAABB_2233);
}

#[test]
fn ldaex_pairs_with_stlex_and_ldrex_with_stlex() {
    // LDAEX R1,[R0] ; STLEX R2,R1,[R0] ; LDREX R1,[R0] ; STLEX R2,R1,[R0]
    let (mut s, mut bus) = setup(&stream(&[
        &[0xE8D0, 0x1FEF],
        &[0xE8C0, 0x1FE2],
        &LDREX_R1_R0,
        &[0xE8C0, 0x1FE2],
    ]));
    for expect in [0u32, 0] {
        step(&mut s, &mut bus);
        s.r[1] += 1;
        step(&mut s, &mut bus);
        assert_eq!(s.r[2], expect);
    }
    assert_eq!(word(&mut bus, DATA), 2);
}

#[test]
fn unaligned_strex_faults_even_without_a_reservation() {
    let (mut s, mut bus) = setup(&STREX_R2_R1_R0);
    s.r[0] = DATA + 2;
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert!(
        matches!(
            err,
            CpuError::BusError(BusError::Alignment { address, .. }) if address == DATA + 2
        ),
        "{err:?}"
    );
}

#[test]
fn lda_and_stl_do_not_touch_the_monitor() {
    // LDREX R1,[R0] ; STL R1,[R0] ; LDA R3,[R0] ; STREX R2,R1,[R0]
    let (mut s, mut bus) = setup(&stream(&[
        &LDREX_R1_R0,
        &[0xE8C0, 0x1FAF],
        &[0xE8D0, 0x3FAF],
        &STREX_R2_R1_R0,
    ]));
    for _ in 0..4 {
        step(&mut s, &mut bus);
    }
    assert_eq!(s.r[2], 0, "own STL/LDA leave the local monitor Exclusive");
}

// --- IT blocks -----------------------------------------------------------

#[test]
fn lslne_w_inside_it_block_is_conditional() {
    // IT NE ; LSLNE.W R0, R1, R2 ; (then) LSL.W R3, R1, R2 unconditionally
    let prog = stream(&[&[0xBF18], &[0xFA01, 0xF002], &[0xFA01, 0xF302]]);
    for (z, expect_r0) in [(true, 0u32), (false, 8u32)] {
        let (mut s, mut bus) = setup(&prog);
        s.r[0] = 0;
        s.r[1] = 1;
        s.r[2] = 3;
        s.apsr.z = z;
        step(&mut s, &mut bus);
        step(&mut s, &mut bus);
        assert_eq!(s.r[0], expect_r0, "Z={z}");
        assert_eq!(s.pc, BASE + 6, "32-bit skip advances by 4");
        step(&mut s, &mut bus);
        assert_eq!(s.r[3], 8);
    }
}

#[test]
fn lsls_w_inside_it_block_still_sets_flags() {
    // IT EQ ; LSLS.W R0, R1, R2 — the 32-bit S form sets flags even inside
    // an IT block (only the 16-bit forms change meaning there).
    let (mut s, mut bus) = setup(&stream(&[&[0xBF08], &[0xFA11, 0xF002]]));
    s.apsr.z = true;
    s.r[1] = 0x8000_0000;
    s.r[2] = 1;
    step(&mut s, &mut bus);
    step(&mut s, &mut bus);
    assert_eq!(s.r[0], 0);
    assert!(s.apsr.z && s.apsr.c && !s.apsr.n);
}

#[test]
fn mlaeq_skipped_when_condition_fails() {
    // IT EQ ; MLAEQ R0, R1, R2, R3
    let (mut s, mut bus) = setup(&stream(&[&[0xBF08], &[0xFB01, 0x3002]]));
    s.r[0] = 0x55;
    s.r[1] = 2;
    s.r[2] = 3;
    s.r[3] = 4;
    s.apsr.z = false;
    step(&mut s, &mut bus);
    step(&mut s, &mut bus);
    assert_eq!(s.r[0], 0x55);
    assert_eq!(s.pc, BASE + 6);
    assert_eq!(s.it_state, 0);
}

// --- Interworking loads to PC -------------------------------------------

#[test]
fn pop_w_pc_with_bit0_clear_halts_invalid_state() {
    let (mut s, mut bus) = setup(&[0xE8BD, 0x8010]); // POP.W {R4, PC}
    s.sp_main = DATA;
    bus.load(DATA, &[4, 0, 0, 0, 0x00, 0x01, 0x00, 0x20]); // PC = 0x20000100
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(
        err,
        CpuError::InvalidState {
            target: 0x2000_0100
        }
    );
}

#[test]
fn ldr_w_pc_with_bit0_clear_halts_invalid_state() {
    let (mut s, mut bus) = setup(&[0xF8D0, 0xF004]); // LDR.W PC, [R0, #4]
    bus.load(DATA + 4, &0x2000_0200u32.to_le_bytes());
    let err = execute_one(&mut s, &mut bus, &()).unwrap_err();
    assert_eq!(
        err,
        CpuError::InvalidState {
            target: 0x2000_0200
        }
    );
}

#[test]
fn pop_w_pc_exc_return_is_written_verbatim() {
    let (mut s, mut bus) = setup(&[0xE8BD, 0x8010]); // POP.W {R4, PC}
    s.sp_main = DATA;
    bus.load(DATA, &[4, 0, 0, 0]);
    bus.load(DATA + 4, &0xFFFF_FFF9u32.to_le_bytes());
    step(&mut s, &mut bus);
    assert_eq!(s.pc, 0xFFFF_FFF9, "system layer sees EXC_RETURN");
    assert_eq!(s.sp_main, DATA + 8);
}

#[test]
fn ldr_w_pc_post_index_writes_back_before_branching() {
    let (mut s, mut bus) = setup(&[0xF85D, 0xFB04]); // LDR.W PC, [SP], #4
    s.sp_main = DATA;
    bus.load(DATA, &0x2000_0041u32.to_le_bytes());
    step(&mut s, &mut bus);
    assert_eq!(s.pc, 0x2000_0040);
    assert_eq!(s.sp_main, DATA + 4);
}

#[test]
fn ldm_misaligned_base_faults() {
    let (mut s, mut bus) = setup(&[0xE890, 0x0006]); // LDMIA.W R0, {R1, R2}
    s.r[0] = DATA + 2;
    assert!(matches!(
        execute_one(&mut s, &mut bus, &()),
        Err(CpuError::BusError(BusError::Alignment { .. }))
    ));
}

#[test]
fn ldrd_misaligned_faults_even_though_ldr_would_not() {
    let (mut s, mut bus) = setup(&[0xE9D0, 0x2300]); // LDRD R2, R3, [R0]
    s.r[0] = DATA + 2;
    assert!(matches!(
        execute_one(&mut s, &mut bus, &()),
        Err(CpuError::BusError(BusError::Alignment { .. }))
    ));
}

// --- Decoder refusals ----------------------------------------------------

/// UNPREDICTABLE register choices and DSP-extension encodings decode as
/// `Undefined` (the decoder refuses to pick an UNPREDICTABLE behaviour; the
/// DSP extension is not implemented).
#[test]
fn unpredictable_and_dsp_encodings_are_undefined() {
    let cases: &[(&str, u16, u16)] = &[
        ("LDM with SP in list", 0xE890, 0x2002),
        ("LDM with PC and LR", 0xE890, 0xC001),
        ("LDM Rn=PC", 0xE89F, 0x0006),
        ("LDM empty list", 0xE890, 0x0000),
        ("LDM! with Rn in list", 0xE8B0, 0x0003),
        ("STM with PC in list", 0xE880, 0x8002),
        ("STM! with Rn in list", 0xE8A0, 0x0003),
        ("SRS/RFE row (op=00)", 0xE810, 0x0006),
        ("UMULL RdLo == RdHi", 0xFBA2, 0x0003),
        ("SMULL RdHi = PC", 0xFB82, 0x0F03),
        ("MUL Rd = SP", 0xFB01, 0xFD02),
        ("MLA Ra = SP", 0xFB01, 0xD002),
        ("LDRD Rt == Rt2", 0xE9D0, 0x2200),
        ("LDRD! Rn == Rt", 0xE9F0, 0x0302),
        ("LDRD Rt2 = PC", 0xE9D0, 0x2F00),
        ("LDRD literal with W=1", 0xE9FF, 0x2302),
        ("STRD Rn = PC", 0xE9CF, 0x2300),
        ("STRD! Rn == Rt2", 0xE9E0, 0x2002),
        ("STREX Rd == Rt", 0xE840, 0x1100),
        ("STREX Rd == Rn", 0xE840, 0x1000),
        ("STREXB Rd == Rt", 0xE8C0, 0x1F41),
        ("LDREX Rn = PC", 0xE85F, 0x1F00),
        ("LDREX Rt = SP", 0xE850, 0xDF00),
        ("TBB Rm = SP", 0xE8D0, 0xF00D),
        ("TBB Rn = SP", 0xE8DD, 0xF001),
        ("TT Rd = SP", 0xE840, 0xFD00),
        ("unallocated E8C op3=0110", 0xE8C0, 0x1F62),
        ("unallocated E8D op3=0010", 0xE8D0, 0x1F2F),
        ("LSL.W Rd = PC", 0xFA01, 0xFF02),
        ("reg-shift row, hw2[6:4] != 0", 0xFA01, 0xF012),
        ("SXTB16 (DSP)", 0xFA2F, 0xF081),
        ("UXTAB16 (DSP)", 0xFA31, 0xF082),
        ("SXTAB Rn = SP", 0xFA4D, 0xF082),
        ("REV.W Rd = SP", 0xFA91, 0xFD81),
        ("SSAT16 (DSP)", 0xF320, 0x0007),
        ("USAT16 (DSP)", 0xF3A0, 0x0007),
        ("SSAT Rd = PC", 0xF301, 0x0F07),
        ("SMLABB (DSP)", 0xFB10, 0x3002),
        ("SMLALBB (DSP)", 0xFBC2, 0x0183),
        ("UADD8 (DSP)", 0xFA81, 0xF042),
        ("STR.W Rt = PC", 0xF8C0, 0xF004),
        ("LDRH.W Rt = PC (unallocated hint)", 0xF8B0, 0xF004),
        ("32-bit CPS (not in M-profile)", 0xF3AF, 0x8600),
    ];
    let mut bad = Vec::new();
    for &(name, hw1, hw2) in cases {
        let insn = decode(hw1, Some(hw2)).unwrap();
        if !matches!(insn, DecodedInsn::Undefined { .. }) {
            bad.push(format!("{name} ({hw1:04X} {hw2:04X}) decoded as {insn:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Should-be-one / should-be-zero bits of the R-4 families are enforced:
/// these words were `Undefined` before R-4 and a violating word is
/// CONSTRAINED UNPREDICTABLE, so the decoder keeps refusing it (THUMB32
/// coverage policy kind 2: no behaviour change that hardware cannot
/// confirm). Every word here is `<UNDEFINED>` / UNPREDICTABLE in
/// `arm-none-eabi-objdump --architecture=armv8-m.main`.
#[test]
fn sbo_sbz_violations_are_undefined() {
    let cases: &[(&str, u16, u16)] = &[
        ("LDREX hw2[11:8] != 1111", 0xE857, 0xB338),
        ("SSAT hw2[5] set", 0xF300, 0x322F),
        ("SSAT hw1[10] set", 0xF700, 0x3207),
        ("TBB hw2[11:8] != 0000", 0xE8D0, 0xF101),
        ("TBB hw2[15:12] != 1111", 0xE8D0, 0xE001),
        ("LDREXB hw2[3:0] != 1111", 0xE8D0, 0x1F40),
        ("LDREXB hw2[11:8] != 1111", 0xE8D0, 0x104F),
        ("LDA hw2[3:0] != 1111", 0xE8D0, 0x1FA0),
        ("STL hw2[3:0] != 1111", 0xE8C0, 0x1FA0),
        ("STL hw2[11:8] != 1111", 0xE8C0, 0x10AF),
        ("STREXB hw2[11:8] != 1111", 0xE8C0, 0x1042),
        ("STLEX hw2[11:8] != 1111", 0xE8C0, 0x10E2),
        ("TT hw2[5:0] != 0", 0xE840, 0xF101),
        ("SXTH.W hw2[6] set", 0xFA0F, 0xF0C1),
        ("hint hw2[13] set", 0xF3AF, 0xA000),
        ("hint hw2[11] set", 0xF3AF, 0x8800),
        ("CLREX hw2[3:0] != 1111", 0xF3BF, 0x8F20),
        ("REV.W Rm copies differ", 0xFA91, 0xF082),
        // BitCount(registers) < 2 is UNPREDICTABLE for LDM/STM T2.
        ("LDMIA.W single register", 0xE890, 0x0002),
        ("STMIA.W single register", 0xE880, 0x0002),
        // LDRT with t == 15 is UNPREDICTABLE (not an interworking load).
        ("LDRT PC", 0xF850, 0xFE00),
    ];
    let mut bad = Vec::new();
    for &(name, hw1, hw2) in cases {
        let insn = decode(hw1, Some(hw2)).unwrap();
        if !matches!(insn, DecodedInsn::Undefined { .. }) {
            bad.push(format!("{name} ({hw1:04X} {hw2:04X}) decoded as {insn:?}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The UNPREDICTABLE rules above must not over-reject: these are the
/// boundary cases gcc actually emits.
#[test]
fn legal_boundary_encodings_decode() {
    let cases: &[(&str, u16, u16)] = &[
        ("LDRD R2, R1, [SP] (Rt2 < Rt)", 0xE9DD, 0x2100),
        ("LDRD with Rn in pair, no writeback", 0xE9D0, 0x0100),
        ("STRD R3, R3, [SP] (Rt == Rt2 store)", 0xE9CD, 0x3300),
        ("LDM without writeback, Rn in list", 0xE890, 0x0003),
        ("POP.W {R4, PC}", 0xE8BD, 0x8010),
        ("PUSH.W {R4-R11, LR}", 0xE92D, 0x4FF0),
        ("TBB [PC, R1]", 0xE8DF, 0xF001),
        ("TT R1, R0", 0xE840, 0xF100),
        ("MOV.W R0, R1, RRX", 0xEA4F, 0x0031),
        ("LDR.W PC, [SP], #4", 0xF85D, 0xFB04),
        ("DBG #0 hint (executes as NOP.W)", 0xF3AF, 0x80F0),
        ("SG (NOP: single security state)", 0xE97F, 0xE97F),
        ("TBB [R0, R1]", 0xE8D0, 0xF001),
        ("STLEX R2, R1, [R0]", 0xE8C0, 0x1FE2),
        ("SSAT R2, #8, R0, LSL #12", 0xF300, 0x3207),
        ("REV.W R0, R1", 0xFA91, 0xF081),
        ("LDRT R1, [R0] (Rt != PC)", 0xF850, 0x1E00),
        ("unallocated hint #32 (NOP.W)", 0xF3AF, 0x8020),
        (
            "LDR.W PC, [PC, #-0xE00] (literal, not LDRT)",
            0xF85F,
            0xFE00,
        ),
    ];
    for &(name, hw1, hw2) in cases {
        let insn = decode(hw1, Some(hw2)).unwrap();
        assert!(
            !matches!(insn, DecodedInsn::Undefined { .. }),
            "{name} ({hw1:04X} {hw2:04X}) must decode"
        );
        assert_eq!(insn.width(), 4, "{name}");
    }
}

// --- Cross-core exclusivity (Rp2350System) --------------------------------

/// Both cores run the same LDREX/ADDS/STREX retry loop in lockstep on one
/// counter, so every iteration is a genuine race (both LDREX the same
/// value). The system's minimal global monitor — a successful STREX clears
/// the other core's overlapping reservation — must make exactly one of
/// them retry: no increment may be lost.
#[test]
fn dual_core_ldrex_strex_increment_loses_no_updates() {
    use essiun_rp2350::system::{CpuCore, Rp2350System};
    const N: u32 = 100;
    const COUNTER: u32 = 0x2000_4000;
    // loop: LDREX r1,[r0] ; ADDS r1,#1 ; STREX r2,r1,[r0] ; CMP r2,#0 ;
    //       BNE loop ; SUBS r3,#1 ; BNE loop ; B .
    let prog: [u16; 10] = [
        0xE850, 0x1F00, 0x3101, 0xE840, 0x1200, 0x2A00, 0xD1F8, 0x3B01, 0xD1F6, 0xE7FE,
    ];
    let mut bytes = Vec::new();
    for hw in prog {
        bytes.extend_from_slice(&hw.to_le_bytes());
    }
    let mut sys = Rp2350System::new();
    sys.bus.sram_mut().load(BASE, &bytes);
    sys.bus.sram_mut().load(COUNTER, &0u32.to_le_bytes());
    sys.launch_core1(BASE | 1, 0x2007_0000, BASE);
    for core in [&mut sys.core0, &mut sys.core1] {
        let CpuCore::Arm(s) = core else {
            unreachable!()
        };
        s.reg.pc = BASE;
        s.reg.sp_main = 0x2007_8000;
        s.reg.r[0] = COUNTER;
        s.reg.r[3] = N;
    }
    let done = |sys: &Rp2350System| {
        [&sys.core0, &sys.core1]
            .iter()
            .all(|c| matches!(c, CpuCore::Arm(s) if s.reg.pc == BASE + 18))
    };
    let mut steps = 0;
    let mut core1_retries = 0;
    while !done(&sys) {
        assert!(sys.step_one(), "halted: {:?}", sys.halt_reason());
        if let CpuCore::Arm(s) = &sys.core1
            && s.reg.pc == BASE + 10
            && s.reg.r[2] == 1
        {
            core1_retries += 1;
        }
        steps += 1;
        assert!(steps < 100_000, "loops did not finish");
    }
    let counter = sys.bus.sram_mut().read32(COUNTER).unwrap();
    assert_eq!(counter, 2 * N, "lost updates across cores");
    assert!(core1_retries > 0, "the lockstep race must actually occur");
}

// --- Alignment choices ------------------------------------------------------

/// TBH reads its table with `MemU` (ARM ARM TBH pseudocode), so an odd
/// table address is permitted (CCR.UNALIGN_TRP = 0) — unlike LDRD/LDM.
#[test]
fn tbh_with_odd_table_address_is_unaligned_access() {
    let (mut s, mut bus) = setup(&[0xE8D0, 0xF011]); // TBH [R0, R1, LSL #1]
    s.r[0] = DATA + 1;
    s.r[1] = 1;
    bus.load(DATA + 3, &[0x10, 0x00]); // entry = 0x0010
    step(&mut s, &mut bus);
    assert_eq!(s.pc, BASE + 4 + 0x20);
}

/// LoadWritePC from LDR requires a word-aligned address (ARM ARM: an
/// unaligned address is UNPREDICTABLE); the emulator faults, consistent
/// with LDM/POP {PC}.
#[test]
fn ldr_w_pc_misaligned_address_faults() {
    let (mut s, mut bus) = setup(&[0xF8D0, 0xF001]); // LDR.W PC, [R0, #1]
    bus.load(DATA, &[0; 8]);
    assert!(matches!(
        execute_one(&mut s, &mut bus, &()),
        Err(CpuError::BusError(BusError::Alignment { .. }))
    ));
}

// --- TT response --------------------------------------------------------------

const TT_R_RW: u32 = (1 << 18) | (1 << 19);

/// With no MPU the default memory map decides R/RW: everything is
/// read/write except the PPB (0xE000_0000..0xE010_0000), which is
/// privileged-only. TTT forces an unprivileged query, so it reports the
/// PPB as inaccessible even from privileged code.
#[test]
fn tt_permissions_follow_the_default_memory_map() {
    // TT R1, R0 ; TTT R2, R0
    let cases: &[(u32, u32, u32)] = &[
        (DATA, TT_R_RW, TT_R_RW),
        (0xE000_ED00, TT_R_RW, 0),
        (0xE00F_FFFC, TT_R_RW, 0),
        (0xE010_0000, TT_R_RW, TT_R_RW),
    ];
    for &(addr, tt, ttt) in cases {
        let (mut s, mut bus) = setup(&[0xE840, 0xF100, 0xE840, 0xF240]);
        s.r[0] = addr;
        step(&mut s, &mut bus);
        step(&mut s, &mut bus);
        assert_eq!(s.r[1], tt, "TT {addr:#010x}");
        assert_eq!(s.r[2], ttt, "TTT {addr:#010x}");
    }
}
