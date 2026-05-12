//! AVR instruction decoder.
//!
//! Decodes 16-bit (and 32-bit) AVR instruction words into `DecodedInsn`.
//! Reference: AVR Instruction Set Manual (Atmel/Microchip).

/// Decoded AVR instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodedInsn {
    // --- Arithmetic / Logic ---
    /// ADD Rd, Rr (0000_11rd_dddd_rrrr)
    Add { d: u8, r: u8 },
    /// ADC Rd, Rr (0001_11rd_dddd_rrrr)
    Adc { d: u8, r: u8 },
    /// SUB Rd, Rr (0001_10rd_dddd_rrrr)
    Sub { d: u8, r: u8 },
    /// SBC Rd, Rr (0000_10rd_dddd_rrrr)
    Sbc { d: u8, r: u8 },
    /// MUL Rd, Rr (1001_11rd_dddd_rrrr) — 8x8 → 16-bit unsigned, R1:R0
    Mul { d: u8, r: u8 },
    /// MULS Rd, Rr (0000_0010_dddd_rrrr) — 8x8 → 16-bit *signed*, R1:R0,
    /// d/r encoded as (actual_reg - 16), so both ∈ R16..R31.
    Muls { d: u8, r: u8 },
    /// MULSU Rd, Rr (0000_0011_0ddd_0rrr) — signed × unsigned 8x8 → 16-bit,
    /// R1:R0. d/r encoded as 3-bit raw values mapping to R16..R23.
    Mulsu { d: u8, r: u8 },
    /// FMUL Rd, Rr (0000_0011_0ddd_1rrr) — fractional unsigned 8x8 → 16-bit,
    /// result shifted left by 1 (Q1.7 × Q1.7 → Q1.15). R1:R0. R16..R23.
    Fmul { d: u8, r: u8 },
    /// FMULS Rd, Rr (0000_0011_1ddd_0rrr) — fractional signed × signed.
    Fmuls { d: u8, r: u8 },
    /// FMULSU Rd, Rr (0000_0011_1ddd_1rrr) — fractional signed × unsigned.
    Fmulsu { d: u8, r: u8 },
    /// SUBI Rd, K (0101_KKKK_dddd_KKKK) d=R16-R31
    Subi { d: u8, k: u8 },
    /// SBCI Rd, K (0100_KKKK_dddd_KKKK) d=R16-R31
    Sbci { d: u8, k: u8 },
    /// ANDI Rd, K (0111_KKKK_dddd_KKKK) d=R16-R31
    Andi { d: u8, k: u8 },
    /// ORI Rd, K (0110_KKKK_dddd_KKKK) d=R16-R31
    Ori { d: u8, k: u8 },
    /// CP Rd, Rr (0001_01rd_dddd_rrrr)
    Cp { d: u8, r: u8 },
    /// CPC Rd, Rr (0000_01rd_dddd_rrrr)
    Cpc { d: u8, r: u8 },
    /// CPI Rd, K (0011_KKKK_dddd_KKKK) d=R16-R31
    Cpi { d: u8, k: u8 },
    /// INC Rd (1001_010d_dddd_0011)
    Inc { d: u8 },
    /// DEC Rd (1001_010d_dddd_1010)
    Dec { d: u8 },
    /// NEG Rd (1001_010d_dddd_0001)
    Neg { d: u8 },
    /// COM Rd (1001_010d_dddd_0000)
    Com { d: u8 },
    /// ADIW Rd, K (1001_0110_KKdd_KKKK) d=24,26,28,30
    Adiw { d: u8, k: u8 },
    /// SBIW Rd, K (1001_0111_KKdd_KKKK) d=24,26,28,30
    Sbiw { d: u8, k: u8 },

    // --- Logic ---
    /// AND Rd, Rr (0010_00rd_dddd_rrrr)
    And { d: u8, r: u8 },
    /// OR Rd, Rr (0010_10rd_dddd_rrrr)
    Or { d: u8, r: u8 },
    /// EOR Rd, Rr (0010_01rd_dddd_rrrr)
    Eor { d: u8, r: u8 },
    /// LSR Rd (1001_010d_dddd_0110)
    Lsr { d: u8 },
    /// ASR Rd (1001_010d_dddd_0101)
    Asr { d: u8 },
    /// ROR Rd (1001_010d_dddd_0111)
    Ror { d: u8 },
    /// SWAP Rd (1001_010d_dddd_0010)
    Swap { d: u8 },

    // --- Branch ---
    /// RJMP k (1100_kkkk_kkkk_kkkk) 12-bit signed offset
    Rjmp { k: i16 },
    /// RCALL k (1101_kkkk_kkkk_kkkk) 12-bit signed offset
    Rcall { k: i16 },
    /// RET (1001_0101_0000_1000)
    Ret,
    /// RETI (1001_0101_0001_1000)
    Reti,
    /// IJMP (1001_0100_0000_1001)
    Ijmp,
    /// ICALL (1001_0101_0000_1001)
    Icall,
    /// BRBS s, k (1111_00kk_kkkk_ksss) branch if SREG bit s is set
    Brbs { s: u8, k: i8 },
    /// BRBC s, k (1111_01kk_kkkk_ksss) branch if SREG bit s is clear
    Brbc { s: u8, k: i8 },
    /// CPSE Rd, Rr (0001_00rd_dddd_rrrr)
    Cpse { d: u8, r: u8 },
    /// SBRC Rr, b (1111_110r_rrrr_0bbb)
    Sbrc { r: u8, b: u8 },
    /// SBRS Rr, b (1111_111r_rrrr_0bbb)
    Sbrs { r: u8, b: u8 },
    /// SBIC A, b (1001_1001_AAAA_Abbb)
    Sbic { a: u8, b: u8 },
    /// SBIS A, b (1001_1011_AAAA_Abbb)
    Sbis { a: u8, b: u8 },

    // --- Data Transfer ---
    /// MOV Rd, Rr (0010_11rd_dddd_rrrr)
    Mov { d: u8, r: u8 },
    /// MOVW Rd, Rr (0000_0001_dddd_rrrr) d,r are even register pairs
    Movw { d: u8, r: u8 },
    /// LDI Rd, K (1110_KKKK_dddd_KKKK) d=R16-R31
    Ldi { d: u8, k: u8 },
    /// LD Rd, X (1001_000d_dddd_1100)
    LdX { d: u8 },
    /// LD Rd, X+ (1001_000d_dddd_1101)
    LdXInc { d: u8 },
    /// LD Rd, -X (1001_000d_dddd_1110)
    LdXDec { d: u8 },
    /// LD Rd, Y+ (1001_000d_dddd_1001)
    LdYInc { d: u8 },
    /// LD Rd, -Y (1001_000d_dddd_1010)
    LdYDec { d: u8 },
    /// LDD Rd, Y+q (10q0_qq0d_dddd_1qqq)
    LddY { d: u8, q: u8 },
    /// LD Rd, Z+ (1001_000d_dddd_0001)
    LdZInc { d: u8 },
    /// LD Rd, -Z (1001_000d_dddd_0010)
    LdZDec { d: u8 },
    /// LDD Rd, Z+q (10q0_qq0d_dddd_0qqq)
    LddZ { d: u8, q: u8 },
    /// ST X, Rr (1001_001r_rrrr_1100)
    StX { r: u8 },
    /// ST X+, Rr (1001_001r_rrrr_1101)
    StXInc { r: u8 },
    /// ST -X, Rr (1001_001r_rrrr_1110)
    StXDec { r: u8 },
    /// ST Y+, Rr (1001_001r_rrrr_1001)
    StYInc { r: u8 },
    /// ST -Y, Rr (1001_001r_rrrr_1010)
    StYDec { r: u8 },
    /// STD Y+q, Rr (10q0_qq1r_rrrr_1qqq)
    StdY { r: u8, q: u8 },
    /// ST Z+, Rr (1001_001r_rrrr_0001)
    StZInc { r: u8 },
    /// ST -Z, Rr (1001_001r_rrrr_0010)
    StZDec { r: u8 },
    /// STD Z+q, Rr (10q0_qq1r_rrrr_0qqq)
    StdZ { r: u8, q: u8 },
    /// LDS Rd, k (32-bit: 1001_000d_dddd_0000 kkkk_kkkk_kkkk_kkkk)
    Lds { d: u8, k: u16 },
    /// STS k, Rr (32-bit: 1001_001r_rrrr_0000 kkkk_kkkk_kkkk_kkkk)
    Sts { r: u8, k: u16 },
    /// LPM Rd, Z (1001_000d_dddd_0100)
    LpmZ { d: u8 },
    /// LPM Rd, Z+ (1001_000d_dddd_0101)
    LpmZInc { d: u8 },
    /// LPM R0, Z (1001_0101_1100_1000) — implicit R0
    Lpm,
    /// PUSH Rr (1001_001r_rrrr_1111)
    Push { r: u8 },
    /// POP Rd (1001_000d_dddd_1111)
    Pop { d: u8 },
    /// IN Rd, A (1011_0AAd_dddd_AAAA) I/O address 0-63
    In { d: u8, a: u8 },
    /// OUT A, Rr (1011_1AAr_rrrr_AAAA) I/O address 0-63
    Out { a: u8, r: u8 },

    // --- Bit ---
    /// SBI A, b (1001_1010_AAAA_Abbb) set bit in I/O register
    Sbi { a: u8, b: u8 },
    /// CBI A, b (1001_1000_AAAA_Abbb) clear bit in I/O register
    Cbi { a: u8, b: u8 },
    /// BST Rd, b (1111_101d_dddd_0bbb) bit store from register to T
    Bst { d: u8, b: u8 },
    /// BLD Rd, b (1111_100d_dddd_0bbb) bit load from T to register
    Bld { d: u8, b: u8 },
    /// BSET s (1001_0100_0sss_1000) set SREG bit
    Bset { s: u8 },
    /// BCLR s (1001_0100_1sss_1000) clear SREG bit
    Bclr { s: u8 },

    // --- Special ---
    /// NOP (0000_0000_0000_0000)
    Nop,
    /// SLEEP (1001_0101_1000_1000)
    Sleep,
    /// WDR (1001_0101_1010_1000)
    Wdr,
    /// BREAK (1001_0101_1001_1000)
    Break,

    // --- 32-bit branch instructions ---
    /// JMP k (32-bit: 1001_010k_kkkk_110k kkkk_kkkk_kkkk_kkkk)
    Jmp { k: u32 },
    /// CALL k (32-bit: 1001_010k_kkkk_111k kkkk_kkkk_kkkk_kkkk)
    Call { k: u32 },

    /// Unknown / unimplemented instruction.
    Unknown { opcode: u16 },
}

/// Lightweight discriminator for `DecodedInsn` variants.
///
/// Used as a typed snapshot key (rather than parsing `Debug` output)
/// and as an exhaustive-match anchor: adding a new variant to
/// `DecodedInsn` forces the `DecodedInsn::kind` match arms below to
/// be updated.
///
/// Variants and their order match `DecodedInsn` exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InsnKind {
    Add,
    Adc,
    Sub,
    Sbc,
    Mul,
    Muls,
    Mulsu,
    Fmul,
    Fmuls,
    Fmulsu,
    Subi,
    Sbci,
    Andi,
    Ori,
    Cp,
    Cpc,
    Cpi,
    Inc,
    Dec,
    Neg,
    Com,
    Adiw,
    Sbiw,
    And,
    Or,
    Eor,
    Lsr,
    Asr,
    Ror,
    Swap,
    Rjmp,
    Rcall,
    Ret,
    Reti,
    Ijmp,
    Icall,
    Brbs,
    Brbc,
    Cpse,
    Sbrc,
    Sbrs,
    Sbic,
    Sbis,
    Mov,
    Movw,
    Ldi,
    LdX,
    LdXInc,
    LdXDec,
    LdYInc,
    LdYDec,
    LddY,
    LdZInc,
    LdZDec,
    LddZ,
    StX,
    StXInc,
    StXDec,
    StYInc,
    StYDec,
    StdY,
    StZInc,
    StZDec,
    StdZ,
    Lds,
    Sts,
    LpmZ,
    LpmZInc,
    Lpm,
    Push,
    Pop,
    In,
    Out,
    Sbi,
    Cbi,
    Bst,
    Bld,
    Bset,
    Bclr,
    Nop,
    Sleep,
    Wdr,
    Break,
    Jmp,
    Call,
    Unknown,
}

impl DecodedInsn {
    /// Discriminator for the variant. See `InsnKind`.
    pub fn kind(&self) -> InsnKind {
        match self {
            DecodedInsn::Add { .. } => InsnKind::Add,
            DecodedInsn::Adc { .. } => InsnKind::Adc,
            DecodedInsn::Sub { .. } => InsnKind::Sub,
            DecodedInsn::Sbc { .. } => InsnKind::Sbc,
            DecodedInsn::Mul { .. } => InsnKind::Mul,
            DecodedInsn::Muls { .. } => InsnKind::Muls,
            DecodedInsn::Mulsu { .. } => InsnKind::Mulsu,
            DecodedInsn::Fmul { .. } => InsnKind::Fmul,
            DecodedInsn::Fmuls { .. } => InsnKind::Fmuls,
            DecodedInsn::Fmulsu { .. } => InsnKind::Fmulsu,
            DecodedInsn::Subi { .. } => InsnKind::Subi,
            DecodedInsn::Sbci { .. } => InsnKind::Sbci,
            DecodedInsn::Andi { .. } => InsnKind::Andi,
            DecodedInsn::Ori { .. } => InsnKind::Ori,
            DecodedInsn::Cp { .. } => InsnKind::Cp,
            DecodedInsn::Cpc { .. } => InsnKind::Cpc,
            DecodedInsn::Cpi { .. } => InsnKind::Cpi,
            DecodedInsn::Inc { .. } => InsnKind::Inc,
            DecodedInsn::Dec { .. } => InsnKind::Dec,
            DecodedInsn::Neg { .. } => InsnKind::Neg,
            DecodedInsn::Com { .. } => InsnKind::Com,
            DecodedInsn::Adiw { .. } => InsnKind::Adiw,
            DecodedInsn::Sbiw { .. } => InsnKind::Sbiw,
            DecodedInsn::And { .. } => InsnKind::And,
            DecodedInsn::Or { .. } => InsnKind::Or,
            DecodedInsn::Eor { .. } => InsnKind::Eor,
            DecodedInsn::Lsr { .. } => InsnKind::Lsr,
            DecodedInsn::Asr { .. } => InsnKind::Asr,
            DecodedInsn::Ror { .. } => InsnKind::Ror,
            DecodedInsn::Swap { .. } => InsnKind::Swap,
            DecodedInsn::Rjmp { .. } => InsnKind::Rjmp,
            DecodedInsn::Rcall { .. } => InsnKind::Rcall,
            DecodedInsn::Ret => InsnKind::Ret,
            DecodedInsn::Reti => InsnKind::Reti,
            DecodedInsn::Ijmp => InsnKind::Ijmp,
            DecodedInsn::Icall => InsnKind::Icall,
            DecodedInsn::Brbs { .. } => InsnKind::Brbs,
            DecodedInsn::Brbc { .. } => InsnKind::Brbc,
            DecodedInsn::Cpse { .. } => InsnKind::Cpse,
            DecodedInsn::Sbrc { .. } => InsnKind::Sbrc,
            DecodedInsn::Sbrs { .. } => InsnKind::Sbrs,
            DecodedInsn::Sbic { .. } => InsnKind::Sbic,
            DecodedInsn::Sbis { .. } => InsnKind::Sbis,
            DecodedInsn::Mov { .. } => InsnKind::Mov,
            DecodedInsn::Movw { .. } => InsnKind::Movw,
            DecodedInsn::Ldi { .. } => InsnKind::Ldi,
            DecodedInsn::LdX { .. } => InsnKind::LdX,
            DecodedInsn::LdXInc { .. } => InsnKind::LdXInc,
            DecodedInsn::LdXDec { .. } => InsnKind::LdXDec,
            DecodedInsn::LdYInc { .. } => InsnKind::LdYInc,
            DecodedInsn::LdYDec { .. } => InsnKind::LdYDec,
            DecodedInsn::LddY { .. } => InsnKind::LddY,
            DecodedInsn::LdZInc { .. } => InsnKind::LdZInc,
            DecodedInsn::LdZDec { .. } => InsnKind::LdZDec,
            DecodedInsn::LddZ { .. } => InsnKind::LddZ,
            DecodedInsn::StX { .. } => InsnKind::StX,
            DecodedInsn::StXInc { .. } => InsnKind::StXInc,
            DecodedInsn::StXDec { .. } => InsnKind::StXDec,
            DecodedInsn::StYInc { .. } => InsnKind::StYInc,
            DecodedInsn::StYDec { .. } => InsnKind::StYDec,
            DecodedInsn::StdY { .. } => InsnKind::StdY,
            DecodedInsn::StZInc { .. } => InsnKind::StZInc,
            DecodedInsn::StZDec { .. } => InsnKind::StZDec,
            DecodedInsn::StdZ { .. } => InsnKind::StdZ,
            DecodedInsn::Lds { .. } => InsnKind::Lds,
            DecodedInsn::Sts { .. } => InsnKind::Sts,
            DecodedInsn::LpmZ { .. } => InsnKind::LpmZ,
            DecodedInsn::LpmZInc { .. } => InsnKind::LpmZInc,
            DecodedInsn::Lpm => InsnKind::Lpm,
            DecodedInsn::Push { .. } => InsnKind::Push,
            DecodedInsn::Pop { .. } => InsnKind::Pop,
            DecodedInsn::In { .. } => InsnKind::In,
            DecodedInsn::Out { .. } => InsnKind::Out,
            DecodedInsn::Sbi { .. } => InsnKind::Sbi,
            DecodedInsn::Cbi { .. } => InsnKind::Cbi,
            DecodedInsn::Bst { .. } => InsnKind::Bst,
            DecodedInsn::Bld { .. } => InsnKind::Bld,
            DecodedInsn::Bset { .. } => InsnKind::Bset,
            DecodedInsn::Bclr { .. } => InsnKind::Bclr,
            DecodedInsn::Nop => InsnKind::Nop,
            DecodedInsn::Sleep => InsnKind::Sleep,
            DecodedInsn::Wdr => InsnKind::Wdr,
            DecodedInsn::Break => InsnKind::Break,
            DecodedInsn::Jmp { .. } => InsnKind::Jmp,
            DecodedInsn::Call { .. } => InsnKind::Call,
            DecodedInsn::Unknown { .. } => InsnKind::Unknown,
        }
    }
}

/// Decode result: instruction + word count (1 or 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decoded {
    pub insn: DecodedInsn,
    /// Number of instruction words consumed (1 for 16-bit, 2 for 32-bit).
    pub words: u8,
}

/// Extract 5-bit Rd from standard positions (bits 8..4).
#[inline]
fn rd5(w: u16) -> u8 {
    ((w >> 4) & 0x1F) as u8
}

/// Extract 5-bit Rr from split positions (bit 9 + bits 3..0).
#[inline]
fn rr5(w: u16) -> u8 {
    (((w >> 5) & 0x10) | (w & 0x0F)) as u8
}

/// Extract 8-bit immediate from KKKK_dddd_KKKK positions.
#[inline]
fn imm8(w: u16) -> u8 {
    (((w >> 4) & 0xF0) | (w & 0x0F)) as u8
}

/// Extract 4-bit Rd for immediate instructions (R16-R31), mapped to R16+d.
#[inline]
fn rd4_imm(w: u16) -> u8 {
    (((w >> 4) & 0x0F) + 16) as u8
}

/// Extract 6-bit displacement q from LDD/STD encoding.
#[inline]
fn disp6(w: u16) -> u8 {
    let q0_2 = (w & 0x07) as u8;
    let q3_4 = ((w >> 10) & 0x03) as u8;
    let q5 = ((w >> 13) & 0x01) as u8;
    q0_2 | (q3_4 << 3) | (q5 << 5)
}

/// Decode one instruction. `word2` is the second word (only used for 32-bit instructions).
pub fn decode(word1: u16, word2: u16) -> Decoded {
    // NOP
    if word1 == 0x0000 {
        return Decoded {
            insn: DecodedInsn::Nop,
            words: 1,
        };
    }

    // MOVW (0000_0001_dddd_rrrr)
    if word1 & 0xFF00 == 0x0100 {
        let d = ((word1 >> 4) & 0x0F) as u8 * 2;
        let r = (word1 & 0x0F) as u8 * 2;
        return Decoded {
            insn: DecodedInsn::Movw { d, r },
            words: 1,
        };
    }

    // MULS Rd, Rr (0000_0010_dddd_rrrr) — d/r are 4-bit raw values
    // mapping to actual_reg = 16 + raw, so both ∈ R16..R31.
    if word1 & 0xFF00 == 0x0200 {
        let d = (((word1 >> 4) & 0x0F) + 16) as u8;
        let r = ((word1 & 0x0F) + 16) as u8;
        return Decoded {
            insn: DecodedInsn::Muls { d, r },
            words: 1,
        };
    }

    // MULSU / FMUL / FMULS / FMULSU share the 0x0300 high byte but
    // distinguish via bits 7 (signed Rd) and 3 (fractional). All four
    // use 3-bit operand fields mapping to R16..R23.
    if word1 & 0xFF00 == 0x0300 {
        let d = (((word1 >> 4) & 0x07) + 16) as u8;
        let r = ((word1 & 0x07) + 16) as u8;
        let signed_d = (word1 >> 7) & 1 != 0;
        let fractional = (word1 >> 3) & 1 != 0;
        let insn = match (signed_d, fractional) {
            (false, false) => DecodedInsn::Mulsu { d, r },
            (false, true) => DecodedInsn::Fmul { d, r },
            (true, false) => DecodedInsn::Fmuls { d, r },
            (true, true) => DecodedInsn::Fmulsu { d, r },
        };
        return Decoded { insn, words: 1 };
    }

    // Decode by top 4 bits first, then refine
    match word1 >> 12 {
        0b0000 => {
            match (word1 >> 10) & 0x03 {
                // 0000_00xx = NOP / MOVW (handled above)
                0b00 => Decoded {
                    insn: DecodedInsn::Unknown { opcode: word1 },
                    words: 1,
                },
                0b01 => Decoded {
                    insn: DecodedInsn::Cpc {
                        d: rd5(word1),
                        r: rr5(word1),
                    },
                    words: 1,
                },
                0b10 => Decoded {
                    insn: DecodedInsn::Sbc {
                        d: rd5(word1),
                        r: rr5(word1),
                    },
                    words: 1,
                },
                0b11 => Decoded {
                    insn: DecodedInsn::Add {
                        d: rd5(word1),
                        r: rr5(word1),
                    },
                    words: 1,
                },
                _ => unreachable!(),
            }
        }
        0b0001 => match (word1 >> 10) & 0x03 {
            0b00 => Decoded {
                insn: DecodedInsn::Cpse {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            0b01 => Decoded {
                insn: DecodedInsn::Cp {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            0b10 => Decoded {
                insn: DecodedInsn::Sub {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            0b11 => Decoded {
                insn: DecodedInsn::Adc {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            _ => unreachable!(),
        },
        0b0010 => match (word1 >> 10) & 0x03 {
            0b00 => Decoded {
                insn: DecodedInsn::And {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            0b01 => Decoded {
                insn: DecodedInsn::Eor {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            0b10 => Decoded {
                insn: DecodedInsn::Or {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            0b11 => Decoded {
                insn: DecodedInsn::Mov {
                    d: rd5(word1),
                    r: rr5(word1),
                },
                words: 1,
            },
            _ => unreachable!(),
        },
        0b0011 => Decoded {
            insn: DecodedInsn::Cpi {
                d: rd4_imm(word1),
                k: imm8(word1),
            },
            words: 1,
        },
        0b0100 => Decoded {
            insn: DecodedInsn::Sbci {
                d: rd4_imm(word1),
                k: imm8(word1),
            },
            words: 1,
        },
        0b0101 => Decoded {
            insn: DecodedInsn::Subi {
                d: rd4_imm(word1),
                k: imm8(word1),
            },
            words: 1,
        },
        0b0110 => Decoded {
            insn: DecodedInsn::Ori {
                d: rd4_imm(word1),
                k: imm8(word1),
            },
            words: 1,
        },
        0b0111 => Decoded {
            insn: DecodedInsn::Andi {
                d: rd4_imm(word1),
                k: imm8(word1),
            },
            words: 1,
        },
        0b1000 | 0b1010 => {
            // LDD/STD with displacement (10q0_qq_d/r_ddddd_q/0qqq)
            let is_store = (word1 >> 9) & 1 != 0;
            let q = disp6(word1);
            let reg = rd5(word1);
            let is_z = (word1 & 0x08) == 0;
            if is_store {
                if is_z {
                    Decoded {
                        insn: DecodedInsn::StdZ { r: reg, q },
                        words: 1,
                    }
                } else {
                    Decoded {
                        insn: DecodedInsn::StdY { r: reg, q },
                        words: 1,
                    }
                }
            } else if is_z {
                Decoded {
                    insn: DecodedInsn::LddZ { d: reg, q },
                    words: 1,
                }
            } else {
                Decoded {
                    insn: DecodedInsn::LddY { d: reg, q },
                    words: 1,
                }
            }
        }
        0b1001 => decode_1001(word1, word2),
        0b1011 => {
            // IN/OUT (1011_0/1_AA_ddddd_AAAA)
            let a = (((word1 >> 5) & 0x30) | (word1 & 0x0F)) as u8;
            let reg = rd5(word1);
            if (word1 >> 11) & 1 == 0 {
                Decoded {
                    insn: DecodedInsn::In { d: reg, a },
                    words: 1,
                }
            } else {
                Decoded {
                    insn: DecodedInsn::Out { a, r: reg },
                    words: 1,
                }
            }
        }
        0b1100 => {
            let k = (word1 & 0x0FFF) as i16;
            // Sign-extend 12-bit
            let k = if k & 0x0800 != 0 { k | !0x0FFF } else { k };
            Decoded {
                insn: DecodedInsn::Rjmp { k },
                words: 1,
            }
        }
        0b1101 => {
            let k = (word1 & 0x0FFF) as i16;
            let k = if k & 0x0800 != 0 { k | !0x0FFF } else { k };
            Decoded {
                insn: DecodedInsn::Rcall { k },
                words: 1,
            }
        }
        0b1110 => Decoded {
            insn: DecodedInsn::Ldi {
                d: rd4_imm(word1),
                k: imm8(word1),
            },
            words: 1,
        },
        0b1111 => decode_1111(word1),
        _ => Decoded {
            insn: DecodedInsn::Unknown { opcode: word1 },
            words: 1,
        },
    }
}

/// Decode instructions starting with 0b1001.
fn decode_1001(word1: u16, word2: u16) -> Decoded {
    // ADIW / SBIW (1001_0110 / 1001_0111)
    if word1 & 0xFF00 == 0x9600 {
        let d = (24 + (((word1 >> 4) & 0x03) * 2)) as u8;
        let k = ((((word1 >> 6) & 0x03) << 4) | (word1 & 0x0F)) as u8;
        return Decoded {
            insn: DecodedInsn::Adiw { d, k },
            words: 1,
        };
    }
    if word1 & 0xFF00 == 0x9700 {
        let d = (24 + (((word1 >> 4) & 0x03) * 2)) as u8;
        let k = ((((word1 >> 6) & 0x03) << 4) | (word1 & 0x0F)) as u8;
        return Decoded {
            insn: DecodedInsn::Sbiw { d, k },
            words: 1,
        };
    }

    // MUL Rd, Rr (1001_11rd_dddd_rrrr) — top 6 bits = 100111
    if word1 & 0xFC00 == 0x9C00 {
        return Decoded {
            insn: DecodedInsn::Mul {
                d: rd5(word1),
                r: rr5(word1),
            },
            words: 1,
        };
    }

    // CBI/SBI/SBIC/SBIS (1001_10xx)
    if (word1 >> 10) == 0b100110 {
        let a = ((word1 >> 3) & 0x1F) as u8;
        let b = (word1 & 0x07) as u8;
        return match (word1 >> 8) & 0x03 {
            0b00 => Decoded {
                insn: DecodedInsn::Cbi { a, b },
                words: 1,
            },
            0b01 => Decoded {
                insn: DecodedInsn::Sbic { a, b },
                words: 1,
            },
            0b10 => Decoded {
                insn: DecodedInsn::Sbi { a, b },
                words: 1,
            },
            0b11 => Decoded {
                insn: DecodedInsn::Sbis { a, b },
                words: 1,
            },
            _ => unreachable!(),
        };
    }

    // Dispatch by bits 11:9 for the 1001_xxxx group
    let group = (word1 >> 9) & 0x07; // bits 11:9
    let d = rd5(word1);
    let low4 = word1 & 0x0F;

    match group {
        // 1001_000d_dddd_xxxx: LD variants + LDS + POP + LPM
        0b000 => {
            return match low4 {
                0x00 => Decoded {
                    insn: DecodedInsn::Lds { d, k: word2 },
                    words: 2,
                },
                0x01 => Decoded {
                    insn: DecodedInsn::LdZInc { d },
                    words: 1,
                },
                0x02 => Decoded {
                    insn: DecodedInsn::LdZDec { d },
                    words: 1,
                },
                0x04 => Decoded {
                    insn: DecodedInsn::LpmZ { d },
                    words: 1,
                },
                0x05 => Decoded {
                    insn: DecodedInsn::LpmZInc { d },
                    words: 1,
                },
                0x09 => Decoded {
                    insn: DecodedInsn::LdYInc { d },
                    words: 1,
                },
                0x0A => Decoded {
                    insn: DecodedInsn::LdYDec { d },
                    words: 1,
                },
                0x0C => Decoded {
                    insn: DecodedInsn::LdX { d },
                    words: 1,
                },
                0x0D => Decoded {
                    insn: DecodedInsn::LdXInc { d },
                    words: 1,
                },
                0x0E => Decoded {
                    insn: DecodedInsn::LdXDec { d },
                    words: 1,
                },
                0x0F => Decoded {
                    insn: DecodedInsn::Pop { d },
                    words: 1,
                },
                _ => Decoded {
                    insn: DecodedInsn::Unknown { opcode: word1 },
                    words: 1,
                },
            };
        }
        // 1001_001r_rrrr_xxxx: ST variants + STS + PUSH
        0b001 => {
            return match low4 {
                0x00 => Decoded {
                    insn: DecodedInsn::Sts { r: d, k: word2 },
                    words: 2,
                },
                0x01 => Decoded {
                    insn: DecodedInsn::StZInc { r: d },
                    words: 1,
                },
                0x02 => Decoded {
                    insn: DecodedInsn::StZDec { r: d },
                    words: 1,
                },
                0x09 => Decoded {
                    insn: DecodedInsn::StYInc { r: d },
                    words: 1,
                },
                0x0A => Decoded {
                    insn: DecodedInsn::StYDec { r: d },
                    words: 1,
                },
                0x0C => Decoded {
                    insn: DecodedInsn::StX { r: d },
                    words: 1,
                },
                0x0D => Decoded {
                    insn: DecodedInsn::StXInc { r: d },
                    words: 1,
                },
                0x0E => Decoded {
                    insn: DecodedInsn::StXDec { r: d },
                    words: 1,
                },
                0x0F => Decoded {
                    insn: DecodedInsn::Push { r: d },
                    words: 1,
                },
                _ => Decoded {
                    insn: DecodedInsn::Unknown { opcode: word1 },
                    words: 1,
                },
            };
        }
        // 1001_010d_dddd_xxxx: single-register ops + misc + JMP/CALL
        0b010 => {
            // Exact-match misc instructions first
            match word1 {
                0x9508 => {
                    return Decoded {
                        insn: DecodedInsn::Ret,
                        words: 1,
                    };
                }
                0x9518 => {
                    return Decoded {
                        insn: DecodedInsn::Reti,
                        words: 1,
                    };
                }
                0x9409 => {
                    return Decoded {
                        insn: DecodedInsn::Ijmp,
                        words: 1,
                    };
                }
                0x9509 => {
                    return Decoded {
                        insn: DecodedInsn::Icall,
                        words: 1,
                    };
                }
                0x9588 => {
                    return Decoded {
                        insn: DecodedInsn::Sleep,
                        words: 1,
                    };
                }
                0x95A8 => {
                    return Decoded {
                        insn: DecodedInsn::Wdr,
                        words: 1,
                    };
                }
                0x9598 => {
                    return Decoded {
                        insn: DecodedInsn::Break,
                        words: 1,
                    };
                }
                0x95C8 => {
                    return Decoded {
                        insn: DecodedInsn::Lpm,
                        words: 1,
                    };
                }
                _ => {}
            }

            // BSET/BCLR (1001_0100_xsss_1000) — bit 7 distinguishes
            // BSET(0)/BCLR(1); bit 8 must be 0 per ISA (mask 0xFF0F
            // includes bit 8 in the fixed pattern, narrower than the
            // previous 0xFE0F which left bit 8 as don't-care).
            if word1 & 0xFF0F == 0x9408 {
                let s = ((word1 >> 4) & 0x07) as u8;
                return if (word1 >> 7) & 1 == 0 {
                    Decoded {
                        insn: DecodedInsn::Bset { s },
                        words: 1,
                    }
                } else {
                    Decoded {
                        insn: DecodedInsn::Bclr { s },
                        words: 1,
                    }
                };
            }

            // JMP (1001_010k_kkkk_110k) / CALL (1001_010k_kkkk_111k)
            if low4 & 0x0C == 0x0C {
                let k_hi = (((word1 >> 4) & 0x1F) as u32) << 17 | ((word1 as u32 & 1) << 16);
                let k = k_hi | word2 as u32;
                return if low4 & 0x02 == 0 {
                    Decoded {
                        insn: DecodedInsn::Jmp { k },
                        words: 2,
                    }
                } else {
                    Decoded {
                        insn: DecodedInsn::Call { k },
                        words: 2,
                    }
                };
            }

            // Single-register ops by low nibble
            return match low4 {
                0x00 => Decoded {
                    insn: DecodedInsn::Com { d },
                    words: 1,
                },
                0x01 => Decoded {
                    insn: DecodedInsn::Neg { d },
                    words: 1,
                },
                0x02 => Decoded {
                    insn: DecodedInsn::Swap { d },
                    words: 1,
                },
                0x03 => Decoded {
                    insn: DecodedInsn::Inc { d },
                    words: 1,
                },
                0x05 => Decoded {
                    insn: DecodedInsn::Asr { d },
                    words: 1,
                },
                0x06 => Decoded {
                    insn: DecodedInsn::Lsr { d },
                    words: 1,
                },
                0x07 => Decoded {
                    insn: DecodedInsn::Ror { d },
                    words: 1,
                },
                0x0A => Decoded {
                    insn: DecodedInsn::Dec { d },
                    words: 1,
                },
                _ => Decoded {
                    insn: DecodedInsn::Unknown { opcode: word1 },
                    words: 1,
                },
            };
        }
        // 1001_011x: ADIW/SBIW (already handled above)
        _ => {}
    }

    Decoded {
        insn: DecodedInsn::Unknown { opcode: word1 },
        words: 1,
    }
}

/// Decode instructions starting with 0b1111.
fn decode_1111(word1: u16) -> Decoded {
    match (word1 >> 10) & 0x03 {
        0b00 => {
            // BRBS (1111_00kk_kkkk_ksss)
            let s = (word1 & 0x07) as u8;
            let k = ((word1 >> 3) & 0x7F) as i8;
            // Sign-extend 7-bit
            let k = if k & 0x40 != 0 { k | !0x7F } else { k };
            Decoded {
                insn: DecodedInsn::Brbs { s, k },
                words: 1,
            }
        }
        0b01 => {
            // BRBC (1111_01kk_kkkk_ksss)
            let s = (word1 & 0x07) as u8;
            let k = ((word1 >> 3) & 0x7F) as i8;
            let k = if k & 0x40 != 0 { k | !0x7F } else { k };
            Decoded {
                insn: DecodedInsn::Brbc { s, k },
                words: 1,
            }
        }
        0b10 => {
            // BLD / BST (1111_10xd_dddd_0bbb) — bit 3 must be 0 per ISA;
            // a 1 there is reserved/undefined so we treat it as Unknown
            // (was previously decoded as BLD/BST regardless).
            if (word1 >> 3) & 1 != 0 {
                return Decoded {
                    insn: DecodedInsn::Unknown { opcode: word1 },
                    words: 1,
                };
            }
            let d = rd5(word1);
            let b = (word1 & 0x07) as u8;
            if (word1 >> 9) & 1 == 0 {
                Decoded {
                    insn: DecodedInsn::Bld { d, b },
                    words: 1,
                }
            } else {
                Decoded {
                    insn: DecodedInsn::Bst { d, b },
                    words: 1,
                }
            }
        }
        0b11 => {
            // SBRC / SBRS (1111_11xr_rrrr_0bbb) — bit 3 must be 0 per ISA.
            if (word1 >> 3) & 1 != 0 {
                return Decoded {
                    insn: DecodedInsn::Unknown { opcode: word1 },
                    words: 1,
                };
            }
            let r = rd5(word1);
            let b = (word1 & 0x07) as u8;
            if (word1 >> 9) & 1 == 0 {
                Decoded {
                    insn: DecodedInsn::Sbrc { r, b },
                    words: 1,
                }
            } else {
                Decoded {
                    insn: DecodedInsn::Sbrs { r, b },
                    words: 1,
                }
            }
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_nop() {
        let d = decode(0x0000, 0);
        assert_eq!(d.insn, DecodedInsn::Nop);
        assert_eq!(d.words, 1);
    }

    #[test]
    fn kind_matches_variant_for_representative_decodes() {
        // NOP (unit variant)
        assert_eq!(decode(0x0000, 0).insn.kind(), InsnKind::Nop);
        // ADD R0, R1 (struct variant)
        assert_eq!(decode(0x0C01, 0).insn.kind(), InsnKind::Add);
    }

    #[test]
    fn decode_add() {
        // ADD R0, R1 → 0000_1100_0000_0001 = 0x0C01
        let d = decode(0x0C01, 0);
        assert_eq!(d.insn, DecodedInsn::Add { d: 0, r: 1 });
    }

    #[test]
    fn decode_ldi() {
        // LDI R16, 0xFF → 1110_1111_0000_1111 = 0xEF0F
        let d = decode(0xEF0F, 0);
        assert_eq!(d.insn, DecodedInsn::Ldi { d: 16, k: 0xFF });
    }

    #[test]
    fn decode_rjmp() {
        // RJMP -1 → 1100_1111_1111_1111 = 0xCFFF
        let d = decode(0xCFFF, 0);
        assert_eq!(d.insn, DecodedInsn::Rjmp { k: -1 });
    }

    #[test]
    fn decode_rjmp_forward() {
        // RJMP +2 → 1100_0000_0000_0010 = 0xC002
        let d = decode(0xC002, 0);
        assert_eq!(d.insn, DecodedInsn::Rjmp { k: 2 });
    }

    #[test]
    fn decode_in_out() {
        // IN R16, 0x3F → 1011_0111_0000_1111 = 0xB70F
        let d = decode(0xB70F, 0);
        assert_eq!(d.insn, DecodedInsn::In { d: 16, a: 0x3F });

        // OUT 0x3F, R16 → 1011_1111_0000_1111 = 0xBF0F
        let d = decode(0xBF0F, 0);
        assert_eq!(d.insn, DecodedInsn::Out { a: 0x3F, r: 16 });
    }

    #[test]
    fn decode_push_pop() {
        // PUSH R0 → 1001_0010_0000_1111 = 0x920F
        let d = decode(0x920F, 0);
        assert_eq!(d.insn, DecodedInsn::Push { r: 0 });

        // POP R0 → 1001_0000_0000_1111 = 0x900F
        let d = decode(0x900F, 0);
        assert_eq!(d.insn, DecodedInsn::Pop { d: 0 });
    }

    #[test]
    fn decode_ret_reti() {
        assert_eq!(decode(0x9508, 0).insn, DecodedInsn::Ret);
        assert_eq!(decode(0x9518, 0).insn, DecodedInsn::Reti);
    }

    #[test]
    fn decode_brbs_breq() {
        // BREQ (BRBS 1, k) with k=-1 → 1111_0011_1111_1001 = 0xF3F9
        let d = decode(0xF3F9, 0);
        assert_eq!(d.insn, DecodedInsn::Brbs { s: 1, k: -1 });
    }

    #[test]
    fn decode_movw() {
        // MOVW R0:R1, R2:R3 → 0000_0001_0000_0001 = 0x0101
        let d = decode(0x0101, 0);
        assert_eq!(d.insn, DecodedInsn::Movw { d: 0, r: 2 });
    }

    #[test]
    fn decode_lds_32bit() {
        // LDS R16, 0x0100 → 1001_0001_0000_0000 + 0x0100
        let d = decode(0x9100, 0x0100);
        assert_eq!(d.insn, DecodedInsn::Lds { d: 16, k: 0x0100 });
        assert_eq!(d.words, 2);
    }

    #[test]
    fn decode_sei_cli() {
        // SEI (BSET 7) → 1001_0100_0111_1000 = 0x9478
        assert_eq!(decode(0x9478, 0).insn, DecodedInsn::Bset { s: 7 });
        // CLI (BCLR 7) → 1001_0100_1111_1000 = 0x94F8
        assert_eq!(decode(0x94F8, 0).insn, DecodedInsn::Bclr { s: 7 });
    }
}
