use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 33 — AVR 16-bit word-pair arithmetic (ADIW / SBIW)
// ---------------------------------------------------------------------------
//
// Two specs sharing encoding `1001_011x_KKdd_KKKK`:
//
// | Mnemonic       | Base   | Operation                              |
// |----------------|--------|----------------------------------------|
// | ADIW Rd+1:Rd,K | 0x9600 | Rd+1:Rd ← Rd+1:Rd + K   (16-bit add)   |
// | SBIW Rd+1:Rd,K | 0x9700 | Rd+1:Rd ← Rd+1:Rd − K   (16-bit sub)   |
//
// Pair register selector `d ∈ {24, 26, 28, 30}` (R25:R24, R27:R26,
// R29:R28, R31:R30). 6-bit unsigned immediate K ∈ 0..63.
//
// Per ATmega328P datasheet §6.4 (ADIW / SBIW): C/Z/N/V/S updated; H, T,
// I unchanged. The flag formulas are simpler than the byte-wise add/sub
// because they operate on the 16-bit MSB only:
//   ADIW: C ← !R15 ∧ Rd15        (carry out of MSB)
//         V ← !Rd15 ∧ R15        (positive→negative wrap)
//   SBIW: C ← R15 ∧ !Rd15        (borrow into MSB)
//         V ← Rd15 ∧ !R15        (negative→positive wrap)
//   N ← R15
//   Z ← (R == 0) (full 16-bit)
//   S ← N ⊕ V

// =============================== ADIW ===============================

fn prop_adiw_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = widearith_real_reg(ops);
    let k = ops[1] as u16;
    let val = pre.cpu.reg_pair(d);
    let expected = val.wrapping_add(k);
    if post.cpu.reg_pair(d) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("ADIW: pair value != Rd+1:Rd + K"))
    }
}

const AVR_ADIW_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == pair + K (16-bit wrapping)",
        check: PropertyCheck::Custom(prop_adiw_result),
    },
    Property {
        name: "Z flag (full 16-bit zero)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                pre.cpu.reg_pair(d).wrapping_add(k) == 0
            },
        },
    },
    Property {
        name: "N flag (result MSB)",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                pre.cpu.reg_pair(d).wrapping_add(k) & 0x8000 != 0
            },
        },
    },
    Property {
        name: "C flag (carry out of MSB)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                let val = pre.cpu.reg_pair(d);
                let result = val.wrapping_add(k);
                (result & 0x8000 == 0) && (val & 0x8000 != 0)
            },
        },
    },
    Property {
        name: "V flag (signed overflow: + → −)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                let val = pre.cpu.reg_pair(d);
                let result = val.wrapping_add(k);
                (val & 0x8000 == 0) && (result & 0x8000 != 0)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "H unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_widearith_spec!(AVR_ADIW, "AVR ADIW Rd+1:Rd,K", 0x9600, AVR_ADIW_PROPERTIES);

// =============================== SBIW ===============================

fn prop_sbiw_result(
    pre: &AvrTestState,
    post: &AvrTestState,
    ops: &[u64],
) -> Result<(), PropFailure> {
    let d = widearith_real_reg(ops);
    let k = ops[1] as u16;
    let val = pre.cpu.reg_pair(d);
    let expected = val.wrapping_sub(k);
    if post.cpu.reg_pair(d) == expected {
        Ok(())
    } else {
        Err(PropFailure::new("SBIW: pair value != Rd+1:Rd - K"))
    }
}

const AVR_SBIW_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == pair - K (16-bit wrapping)",
        check: PropertyCheck::Custom(prop_sbiw_result),
    },
    Property {
        name: "Z flag (full 16-bit zero)",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                pre.cpu.reg_pair(d).wrapping_sub(k) == 0
            },
        },
    },
    Property {
        name: "N flag (result MSB)",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                pre.cpu.reg_pair(d).wrapping_sub(k) & 0x8000 != 0
            },
        },
    },
    Property {
        name: "C flag (borrow into MSB)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                let val = pre.cpu.reg_pair(d);
                let result = val.wrapping_sub(k);
                (result & 0x8000 != 0) && (val & 0x8000 == 0)
            },
        },
    },
    Property {
        name: "V flag (signed overflow: − → +)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = widearith_real_reg(ops);
                let k = ops[1] as u16;
                let val = pre.cpu.reg_pair(d);
                let result = val.wrapping_sub(k);
                (val & 0x8000 != 0) && (result & 0x8000 == 0)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "H unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_widearith_spec!(AVR_SBIW, "AVR SBIW Rd+1:Rd,K", 0x9700, AVR_SBIW_PROPERTIES);
