use super::*;

// ---------------------------------------------------------------------------
// Phase S-2 Step 30 — AVR single-register (Rd-only) family
// ---------------------------------------------------------------------------
//
// All eight share encoding `1001_010d_dddd_xxxx`. The low nibble selects
// the opcode:
//
// | xxxx | Mnemonic | Operation                  | Notable flags        |
// |------|----------|----------------------------|----------------------|
// | 0000 | COM Rd   | Rd ← NOT(Rd)               | C=1, V=0             |
// | 0001 | NEG Rd   | Rd ← 0 − Rd                | C, H, V from result  |
// | 0010 | SWAP Rd  | Rd ← swap nibbles          | (no flag change)     |
// | 0011 | INC Rd   | Rd ← Rd + 1                | C, H unchanged       |
// | 0101 | ASR Rd   | Rd ← Rd >> 1, sign-extend  | C ← bit0(pre)        |
// | 0110 | LSR Rd   | Rd ← Rd >> 1               | N=0; C ← bit0(pre)   |
// | 0111 | ROR Rd   | Rd ← (Rd>>1) | (C<<7)      | reads pre.C          |
// | 1010 | DEC Rd   | Rd ← Rd − 1                | C, H unchanged       |
//
// Per ATmega328P datasheet §6.4 (per-mnemonic entries). Properties below
// only assert the flags the datasheet says are affected; flags that the
// datasheet leaves untouched are checked with `FlagUnchanged` so a buggy
// emulator that accidentally clears them would fail loudly.

// =============================== COM Rd ===============================
//
// One's complement. `Rd ← NOT(Rd); C ← 1; V ← 0; N, Z from result;
// S ← N ⊕ V (= N here); H, T, I unchanged`.

const AVR_COM_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == NOT(Rd)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                (!pre.cpu.r[d]) as u64
            },
        },
    },
    Property {
        name: "C flag (always 1)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |_pre: &AvrTestState, _ops: &[u64]| true,
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(!pre.cpu.r[d]).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(!pre.cpu.r[d]).1
            },
        },
    },
    Property {
        name: "V flag (always 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_spec!(AVR_COM, "AVR COM Rd", 0x9400, AVR_COM_PROPERTIES);

// =============================== NEG Rd ===============================
//
// Two's complement. `Rd ← (0 − Rd); C ← (R != 0); V ← (R == 0x80);
// H ← R3 | Rd3; N, Z from result; S ← N ⊕ V; T, I unchanged`.

const AVR_NEG_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == 0 - Rd",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                0u8.wrapping_sub(pre.cpu.r[d]) as u64
            },
        },
    },
    Property {
        name: "C flag (R != 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                0u8.wrapping_sub(pre.cpu.r[d]) != 0
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(0u8.wrapping_sub(pre.cpu.r[d])).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(0u8.wrapping_sub(pre.cpu.r[d])).1
            },
        },
    },
    Property {
        name: "V flag (R == 0x80)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                0u8.wrapping_sub(pre.cpu.r[d]) == 0x80
            },
        },
    },
    Property {
        name: "H flag (R3 | Rd3)",
        check: PropertyCheck::FlagEq {
            flag: SREG_H,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let result = 0u8.wrapping_sub(rd);
                (result & 0x08 != 0) || (rd & 0x08 != 0)
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_spec!(AVR_NEG, "AVR NEG Rd", 0x9401, AVR_NEG_PROPERTIES);

// =============================== SWAP Rd ===============================
//
// Nibble swap. `Rd ← (Rd[3:0] << 4) | (Rd[7:4] >> 4)`. **No flag
// updates** — every SREG bit is preserved.

const AVR_SWAP_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == nibble-swap(Rd)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d].rotate_left(4) as u64
            },
        },
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "Z flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_Z),
    },
    Property {
        name: "N flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_N),
    },
    Property {
        name: "V flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_V),
    },
    Property {
        name: "S flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_S),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_spec!(AVR_SWAP, "AVR SWAP Rd", 0x9402, AVR_SWAP_PROPERTIES);

// =============================== INC Rd ===============================
//
// Increment. `Rd ← Rd + 1; V ← (pre == 0x7F); N, Z from result;
// S ← N ⊕ V; C, H, T, I unchanged`.

const AVR_INC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd + 1",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d].wrapping_add(1) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(pre.cpu.r[d].wrapping_add(1)).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(pre.cpu.r[d].wrapping_add(1)).1
            },
        },
    },
    Property {
        name: "V flag (pre == 0x7F)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d] == 0x7F
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_spec!(AVR_INC, "AVR INC Rd", 0x9403, AVR_INC_PROPERTIES);

// =============================== DEC Rd ===============================
//
// Decrement. `Rd ← Rd − 1; V ← (pre == 0x80); N, Z from result;
// S ← N ⊕ V; C, H, T, I unchanged`.

const AVR_DEC_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd - 1",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d].wrapping_sub(1) as u64
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(pre.cpu.r[d].wrapping_sub(1)).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                nz_u8(pre.cpu.r[d].wrapping_sub(1)).1
            },
        },
    },
    Property {
        name: "V flag (pre == 0x80)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d] == 0x80
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "C flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_C),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_spec!(AVR_DEC, "AVR DEC Rd", 0x940A, AVR_DEC_PROPERTIES);

// =============================== ASR Rd ===============================
//
// Arithmetic shift right (sign-preserving). `Rd ← (Rd >> 1) | (Rd & 0x80);
// C ← bit0(pre); N from result MSB; Z from result;
// V ← N ⊕ C; S ← N ⊕ V; H, T, I unchanged`.

const AVR_ASR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == ASR(Rd)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                ((rd >> 1) | (rd & 0x80)) as u64
            },
        },
    },
    Property {
        name: "C flag (bit0 of pre.Rd)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d] & 1 != 0
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let result = (rd >> 1) | (rd & 0x80);
                nz_u8(result).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let result = (rd >> 1) | (rd & 0x80);
                nz_u8(result).1
            },
        },
    },
    Property {
        name: "V flag (N XOR C)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let result = (rd >> 1) | (rd & 0x80);
                let n = nz_u8(result).0;
                let c = rd & 1 != 0;
                n ^ c
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_spec!(AVR_ASR, "AVR ASR Rd", 0x9405, AVR_ASR_PROPERTIES);

// =============================== LSR Rd ===============================
//
// Logical shift right. `Rd ← Rd >> 1; C ← bit0(pre); N ← 0; Z from result;
// V ← N ⊕ C (= C since N=0); S ← N ⊕ V (= V); H, T, I unchanged`.

const AVR_LSR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == Rd >> 1",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                (pre.cpu.r[d] >> 1) as u64
            },
        },
    },
    Property {
        name: "C flag (bit0 of pre.Rd)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d] & 1 != 0
            },
        },
    },
    Property {
        name: "N flag (always 0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |_pre: &AvrTestState, _ops: &[u64]| false,
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                (pre.cpu.r[d] >> 1) == 0
            },
        },
    },
    Property {
        name: "V flag (== C since N=0)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d] & 1 != 0
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_spec!(AVR_LSR, "AVR LSR Rd", 0x9406, AVR_LSR_PROPERTIES);

// =============================== ROR Rd ===============================
//
// Rotate right through carry. `Rd ← (Rd >> 1) | (pre.C << 7);
// C ← bit0(pre.Rd); N, Z from result; V ← N ⊕ C; S ← N ⊕ V;
// H, T, I unchanged`. The pre-state C is fed in via `init_C` operand.

const AVR_ROR_PROPERTIES: &[Property<AvrTestState>] = &[
    Property {
        name: "result == ROR(Rd, pre.C)",
        check: PropertyCheck::RegEq {
            reg_op: 0,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let cin = (ops[2] & 1) as u8;
                ((rd >> 1) | (cin << 7)) as u64
            },
        },
    },
    Property {
        name: "C flag (bit0 of pre.Rd)",
        check: PropertyCheck::FlagEq {
            flag: SREG_C,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                pre.cpu.r[d] & 1 != 0
            },
        },
    },
    Property {
        name: "N flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_N,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let cin = (ops[2] & 1) as u8;
                let result = (rd >> 1) | (cin << 7);
                nz_u8(result).0
            },
        },
    },
    Property {
        name: "Z flag",
        check: PropertyCheck::FlagEq {
            flag: SREG_Z,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let cin = (ops[2] & 1) as u8;
                let result = (rd >> 1) | (cin << 7);
                nz_u8(result).1
            },
        },
    },
    Property {
        name: "V flag (N XOR C)",
        check: PropertyCheck::FlagEq {
            flag: SREG_V,
            expected: |pre: &AvrTestState, ops: &[u64]| {
                let d = ops[0] as usize;
                let rd = pre.cpu.r[d];
                let cin = (ops[2] & 1) as u8;
                let result = (rd >> 1) | (cin << 7);
                let n = nz_u8(result).0;
                let c = rd & 1 != 0;
                n ^ c
            },
        },
    },
    Property {
        name: "S flag (S == N XOR V)",
        check: PropertyCheck::Custom(prop_avr_carry_s),
    },
    Property {
        name: "H flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_H),
    },
    Property {
        name: "T flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_T),
    },
    Property {
        name: "I flag unchanged",
        check: PropertyCheck::FlagUnchanged(SREG_I),
    },
    Property {
        name: "PC advances by 1 word",
        check: PropertyCheck::PcAdvanceBytes(2),
    },
];

avr_rd_with_c_spec!(AVR_ROR, "AVR ROR Rd", 0x9407, AVR_ROR_PROPERTIES);
