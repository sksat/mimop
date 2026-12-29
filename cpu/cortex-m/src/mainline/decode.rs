use super::decode_int;
use super::dsp;

/// Decode error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// Need second halfword for 32-bit instruction but none provided.
    Need32BitHalfword,
}

/// Decoded Cortex-M33 (ARMv8-M Thumb-2) instruction.
///
/// This is a new implementation — NOT an extension of the M0+ decoder.
/// The Thumb-2 32-bit encoding space is fundamentally different.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodedInsn {
    // --- Thumb-16: Shift (imm5) ---
    /// LSLS Rd, Rm, #imm5 (imm5==0 encodes MOVS Rd, Rm with flag update)
    LslImm {
        rd: u8,
        rm: u8,
        imm5: u8,
    },
    /// LSRS Rd, Rm, #imm5 (imm5==0 means shift by 32)
    LsrImm {
        rd: u8,
        rm: u8,
        imm5: u8,
    },
    /// ASRS Rd, Rm, #imm5 (imm5==0 means shift by 32)
    AsrImm {
        rd: u8,
        rm: u8,
        imm5: u8,
    },

    // --- Thumb-16: Add/Sub (3-reg / imm3) ---
    /// ADDS Rd, Rn, Rm
    AddReg3 {
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// SUBS Rd, Rn, Rm
    SubReg3 {
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// ADDS Rd, Rn, #imm3
    AddImm3 {
        rd: u8,
        rn: u8,
        imm3: u8,
    },
    /// SUBS Rd, Rn, #imm3
    SubImm3 {
        rd: u8,
        rn: u8,
        imm3: u8,
    },

    // --- Thumb-16: Mov/Cmp/Add/Sub (imm8) ---
    /// MOVS Rd, #imm8
    MovsImm8 {
        rd: u8,
        imm8: u8,
    },
    /// CMP Rn, #imm8
    CmpImm8 {
        rn: u8,
        imm8: u8,
    },
    /// ADDS Rdn, #imm8
    AddImm8 {
        rdn: u8,
        imm8: u8,
    },
    /// SUBS Rdn, #imm8
    SubImm8 {
        rdn: u8,
        imm8: u8,
    },

    // --- Thumb-16: Data processing (register, opcode bits [9:6]) ---
    /// ANDS Rdn, Rm
    AndReg {
        rdn: u8,
        rm: u8,
    },
    /// EORS Rdn, Rm
    EorReg {
        rdn: u8,
        rm: u8,
    },
    /// LSLS Rdn, Rs (register shift amount)
    LslReg {
        rdn: u8,
        rs: u8,
    },
    /// LSRS Rdn, Rs
    LsrReg {
        rdn: u8,
        rs: u8,
    },
    /// ASRS Rdn, Rs
    AsrReg {
        rdn: u8,
        rs: u8,
    },
    /// ADCS Rdn, Rm (add with carry)
    AdcReg {
        rdn: u8,
        rm: u8,
    },
    /// SBCS Rdn, Rm (subtract with carry)
    SbcReg {
        rdn: u8,
        rm: u8,
    },
    /// RORS Rdn, Rs
    RorReg {
        rdn: u8,
        rs: u8,
    },
    /// TST Rn, Rm (AND, discard result)
    TstReg {
        rn: u8,
        rm: u8,
    },
    /// RSBS Rd, Rn, #0 (NEG)
    RsbImm {
        rd: u8,
        rn: u8,
    },
    /// CMP Rn, Rm (low register)
    CmpReg {
        rn: u8,
        rm: u8,
    },
    /// CMN Rn, Rm
    CmnReg {
        rn: u8,
        rm: u8,
    },
    /// ORRS Rdn, Rm
    OrrReg {
        rdn: u8,
        rm: u8,
    },
    /// MULS Rdn, Rn
    MulReg {
        rdn: u8,
        rn: u8,
    },
    /// BICS Rdn, Rm
    BicReg {
        rdn: u8,
        rm: u8,
    },
    /// MVNS Rd, Rm
    MvnReg {
        rd: u8,
        rm: u8,
    },

    // --- Thumb-16: Special data / high register ---
    /// ADD Rd, Rm (high register, no flags; Rd or Rm may be PC)
    AddRegHigh {
        rd: u8,
        rm: u8,
    },
    /// CMP Rn, Rm (high register, T2 encoding)
    CmpRegHigh {
        rn: u8,
        rm: u8,
    },
    /// MOV Rd, Rm (high register, no flags; Rd or Rm may be PC)
    MovRegHigh {
        rd: u8,
        rm: u8,
    },

    // --- Thumb-16: Sign/zero extend ---
    /// SXTH Rd, Rm (sign-extend halfword to word)
    Sxth {
        rd: u8,
        rm: u8,
    },
    /// SXTB Rd, Rm (sign-extend byte to word)
    Sxtb {
        rd: u8,
        rm: u8,
    },
    /// UXTH Rd, Rm (zero-extend halfword)
    Uxth {
        rd: u8,
        rm: u8,
    },
    /// UXTB Rd, Rm (zero-extend byte)
    Uxtb {
        rd: u8,
        rm: u8,
    },

    // --- Thumb-16: Reverse bytes ---
    /// REV Rd, Rm (reverse word bytes)
    Rev {
        rd: u8,
        rm: u8,
    },
    /// REV16 Rd, Rm (reverse bytes in each halfword)
    Rev16 {
        rd: u8,
        rm: u8,
    },
    /// REVSH Rd, Rm (reverse bytes of low halfword, sign-extend)
    Revsh {
        rd: u8,
        rm: u8,
    },

    // --- Thumb-16: Load/Store (register offset) ---
    /// STR Rt, `[Rn, Rm]`
    StrReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    /// STRH Rt, `[Rn, Rm]`
    StrhReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    /// STRB Rt, `[Rn, Rm]`
    StrbReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    /// LDRSB Rt, `[Rn, Rm]` (sign-extend byte)
    LdrsbReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    /// LDR Rt, `[Rn, Rm]`
    LdrReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    /// LDRH Rt, `[Rn, Rm]`
    LdrhReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    /// LDRB Rt, `[Rn, Rm]`
    LdrbReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },
    /// LDRSH Rt, `[Rn, Rm]` (sign-extend halfword)
    LdrshReg {
        rt: u8,
        rn: u8,
        rm: u8,
    },

    // --- Thumb-16: Load/Store (immediate offset) ---
    /// STR Rt, `[Rn, #imm5*4]`
    StrImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    /// LDR Rt, `[Rn, #imm5*4]`
    LdrImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    /// STRB Rt, `[Rn, #imm5]`
    StrbImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    /// LDRB Rt, `[Rn, #imm5]`
    LdrbImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    /// STRH Rt, `[Rn, #imm5*2]`
    StrhImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },
    /// LDRH Rt, `[Rn, #imm5*2]`
    LdrhImm {
        rt: u8,
        rn: u8,
        imm5: u8,
    },

    // --- Thumb-16: Load/Store (SP-relative) ---
    /// STR Rt, `[SP, #imm8*4]`
    StrSpImm {
        rt: u8,
        imm8: u8,
    },
    /// LDR Rt, `[SP, #imm8*4]`
    LdrSpImm {
        rt: u8,
        imm8: u8,
    },

    // --- Thumb-16: Load literal (PC-relative) ---
    /// LDR Rt, `[PC, #imm8*4]`
    LdrLiteral {
        rt: u8,
        imm8: u8,
    },

    // --- Thumb-16: Generate address ---
    /// ADR Rd, label  (Rd = (pc + 4) & !3 + imm8*4)
    Adr {
        rd: u8,
        imm8: u8,
    },
    /// ADD Rd, SP, #imm8*4
    AddSpImm {
        rd: u8,
        imm8: u8,
    },
    /// ADD SP, SP, #imm7*4
    AddSpSp {
        imm7: u8,
    },
    /// SUB SP, SP, #imm7*4
    SubSpSp {
        imm7: u8,
    },

    // --- Thumb-16: Load/Store Multiple ---
    /// LDMIA Rn!, {register_list}
    Ldm {
        rn: u8,
        register_list: u8,
    },
    /// STMIA Rn!, {register_list}
    Stm {
        rn: u8,
        register_list: u8,
    },

    // --- Thumb-16: Push/Pop ---
    /// PUSH {register_list, LR?}
    Push {
        register_list: u8,
        lr: bool,
    },
    /// POP {register_list, PC?}
    Pop {
        register_list: u8,
        pc: bool,
    },

    // --- Thumb-16: Branch ---
    /// B`<cond>` label  (T1, 8-bit signed offset, pre-scaled to bytes)
    BranchCond {
        cond: u8,
        imm8: i32,
    },
    /// B label  (T2, 11-bit signed offset, pre-scaled to bytes)
    BranchUncond {
        imm11: i32,
    },
    /// BX Rm (branch and exchange; may be EXC_RETURN if Rm high bits are set)
    Bx {
        rm: u8,
    },
    /// BLX Rm (branch-link exchange: LR = next instruction, PC = Rm & !1)
    Blx {
        rm: u8,
    },
    /// Armv8-M Secure branch with possible Non-secure transition.
    Bxns {
        rm: u8,
    },
    Blxns {
        rm: u8,
    },
    /// Secure Gateway instruction.
    Sg,

    // --- Thumb-32: Branch with link ---
    /// BL label  (32-bit, 25-bit signed offset, pre-scaled to bytes)
    Bl {
        offset: i32,
    },

    // --- Thumb-32: Wide branches ---
    /// B`<cond>`.W label (T3): 21-bit signed offset for conditional branch,
    /// wider range than the 16-bit BranchCond form. 4-byte-wide instruction.
    BranchCondWide {
        cond: u8,
        offset: i32,
    },
    /// B.W label (T4): 25-bit signed offset for unconditional branch
    /// (same encoding formula as BL but does not update LR). 4 bytes.
    BranchUncondWide {
        offset: i32,
    },

    // --- Thumb-16: Compare and branch on zero ---
    /// CBZ Rn, label — branch forward if Rn == 0 (forward-only, 0..=126 bytes)
    Cbz {
        rn: u8,
        offset: i32,
    },
    /// CBNZ Rn, label — branch forward if Rn != 0
    Cbnz {
        rn: u8,
        offset: i32,
    },

    // --- Thumb-16: Supervisor / Breakpoint ---
    /// SVC #imm8
    Svc {
        imm8: u8,
    },
    /// BKPT #imm8
    Bkpt {
        imm8: u8,
    },

    // --- Thumb-16: Hints (NOP-family) ---
    Nop,
    Yield,
    Wfe,
    Wfi,
    Sev,

    // --- Thumb-16: If-Then (ITSTATE setup) ---
    /// IT{x{y{z}}} cond — sets ITSTATE to (firstcond<<4) | mask.
    /// Not conditional on any existing IT block; the IT instruction is
    /// always executed (nested IT is UNPREDICTABLE per ARMv8-M).
    It {
        firstcond: u8,
        mask: u8,
    },

    // --- Thumb-16: Change Processor State ---
    /// CPSIE i — enable interrupts (PRIMASK := 0)
    Cpsie,
    /// CPSID i — disable interrupts (PRIMASK := 1)
    Cpsid,
    /// CPSIE f — enable HardFault-level (FAULTMASK := 0). ARMv8-M Mainline.
    CpsieF,
    /// CPSID f — disable all but HardFault/NMI (FAULTMASK := 1).
    CpsidF,
    /// CPSIE if / CPSID if — combined I+F write. Both AIF bits set.
    CpsieIf,
    CpsidIf,

    // --- Thumb-32: System register access ---
    /// MRS Rd, <spec_reg>  (read special register)
    Mrs {
        rd: u8,
        sysm: u8,
    },
    /// MSR <spec_reg>, Rn  (write special register). `mask` is `hw2[11:10]`
    /// (bit 1 = `nzcvq`, bit 0 = `g`); it is `0b10` for every register
    /// except the APSR forms (SYSm 0..=3), where `APSR_g` (01) and
    /// `APSR_nzcvqg` (11) are valid with the DSP extension.
    Msr {
        rn: u8,
        sysm: u8,
        mask: u8,
    },

    // --- Thumb-32: Memory barriers (NOP on single-core emulator) ---
    Dmb,
    Dsb,
    Isb,

    // --- Thumb-32: Data processing (plain binary immediate, no flags) ---
    /// MOVW Rd, #imm16 (zero-extended 16-bit load)
    MovwImm16 {
        rd: u8,
        imm16: u16,
    },
    /// MOVT Rd, #imm16 (sets upper halfword only)
    MovtImm16 {
        rd: u8,
        imm16: u16,
    },
    /// ADDW Rd, Rn, #imm12 (zero-extended immediate, no flags)
    AddwImm {
        rd: u8,
        rn: u8,
        imm12: u16,
    },
    /// SUBW Rd, Rn, #imm12 (zero-extended immediate, no flags)
    SubwImm {
        rd: u8,
        rn: u8,
        imm12: u16,
    },

    // --- Thumb-32: Data processing (modified immediate) ---
    /// A data-processing operation whose second operand is a ThumbExpandImm
    /// 12-bit immediate. The raw `imm12` is stored verbatim so the executor
    /// can re-expand it with the *current* APSR.C as carry_in (the special
    /// case `imm12[11:10]`==00 returns carry_out = carry_in unchanged).
    ///
    /// `op` selects the ALU operation; move/compare variants (MOV/MVN/TST/
    /// TEQ/CMP/CMN) are produced by the decoder from the canonical encoding
    /// where Rn=15 or Rd=15 with S=1.
    DataProcImm {
        op: DataProcOp,
        rd: u8,
        rn: u8,
        imm12: u16,
        setflags: bool,
    },

    // --- Thumb-32: Data processing (shifted register) ---
    /// A data-processing operation whose second operand is a shifted
    /// register (`Rm SHIFT #imm5`). The shift is resolved at decode time so
    /// execution can use the immediate-shift path.
    ///
    /// MOV.W with type=LSL and imm5=0 is the plain register move; the other
    /// shift types produce LSL.W/LSR.W/ASR.W/ROR.W immediate mnemonics when
    /// `op == Mov`.
    DataProcReg {
        op: DataProcOp,
        rd: u8,
        rn: u8,
        rm: u8,
        shift: ImmShift,
        setflags: bool,
    },

    // --- Thumb-32: Count leading zeros / reverse bits ---
    /// CLZ Rd, Rm
    Clz {
        rd: u8,
        rm: u8,
    },
    /// RBIT Rd, Rm
    Rbit {
        rd: u8,
        rm: u8,
    },

    // --- Thumb-32: Integer divide ---
    /// SDIV Rd, Rn, Rm (signed, truncates toward zero; div-by-0 returns 0)
    Sdiv {
        rd: u8,
        rn: u8,
        rm: u8,
    },
    /// UDIV Rd, Rn, Rm (unsigned; div-by-0 returns 0)
    Udiv {
        rd: u8,
        rn: u8,
        rm: u8,
    },

    // --- Thumb-32: Bit field operations ---
    /// BFI Rd, Rn, #lsb, #width
    Bfi {
        rd: u8,
        rn: u8,
        lsb: u8,
        width: u8,
    },
    /// BFC Rd, #lsb, #width (BFI with Rn=15)
    Bfc {
        rd: u8,
        lsb: u8,
        width: u8,
    },
    /// UBFX Rd, Rn, #lsb, #width
    Ubfx {
        rd: u8,
        rn: u8,
        lsb: u8,
        width: u8,
    },
    /// SBFX Rd, Rn, #lsb, #width
    Sbfx {
        rd: u8,
        rn: u8,
        lsb: u8,
        width: u8,
    },

    // --- Thumb-32: Load/Store single data item ---
    /// Load or store with immediate offset (T3 or T4 encoding).
    ///
    /// `imm` is the signed byte offset pre-computed by the decoder (T3 is
    /// always positive up to 4095; T4 is signed 8-bit with U bit applied).
    /// Addressing is determined by `index` (pre/post) and `wback` (whether
    /// the computed effective address is written back into Rn):
    ///   - index=true, wback=false: offset `[Rn, #imm]`
    ///   - index=true, wback=true:  pre-index `[Rn, #imm]!`
    ///   - index=false, wback=true: post-index `[Rn], #imm`
    ///
    /// `unpriv`: the LDRT / STRT family (T4 with P:U:W = 110 — offset
    /// addressing, positive imm8): the access is made as unprivileged
    /// whatever the executing context (`BusAccessor::set_access_mode`).
    LoadStoreImm {
        op: LoadStoreOp,
        rt: u8,
        rn: u8,
        imm: i32,
        index: bool,
        wback: bool,
        unpriv: bool,
    },
    /// Load or store with register offset and optional LSL shift (T2).
    /// Effective address = `Rn + (Rm << shift)`. No writeback.
    LoadStoreReg {
        op: LoadStoreOp,
        rt: u8,
        rn: u8,
        rm: u8,
        shift: u8, // 0..=3 (imm2 LSL amount)
    },
    /// PC-relative literal load (Thumb-2 32-bit): LDR/LDRB/LDRH/LDRSB/LDRSH
    /// with Rn=PC. Base address is `Align(pc, 4)` and `imm` is signed.
    LoadStoreLiteral {
        op: LoadStoreOp,
        rt: u8,
        imm: i32,
    },
    /// Memory hint (PLD / PLDW / PLI or reserved). Functionally a NOP on the emulator. Kept
    /// as an explicit variant so the decoder doesn't silently drop them on
    /// firmware that emits the hint encodings.
    PreloadHint,

    // --- Thumb-32: integer ISA completion (Phase R-4) ---
    //
    // UNPREDICTABLE register choices (SP/PC where the ARMv8-M ARM says
    // UNPREDICTABLE, overlapping destinations, ...) decode as `Undefined`,
    // like the existing T4 load/store `Rt == Rn` writeback rule.
    /// LSL/LSR/ASR/ROR{S}.W Rd, Rn, Rm — shift amount is `Rm[7:0]`.
    ShiftRegW {
        shift_type: ShiftType,
        rd: u8,
        rn: u8,
        rm: u8,
        setflags: bool,
    },
    /// SXTB/SXTH/UXTB/UXTH.W Rd, Rm{, ROR #rot} (`rn == None`) and the
    /// accumulating SXTAB/SXTAH/UXTAB/UXTAH Rd, Rn, Rm{, ROR #rot}.
    /// `rotation` is in bits (0/8/16/24).
    ExtendW {
        op: ExtendOp,
        rd: u8,
        rn: Option<u8>,
        rm: u8,
        rotation: u8,
    },
    /// REV.W / REV16.W / REVSH.W Rd, Rm.
    ReverseW {
        op: ReverseOp,
        rd: u8,
        rm: u8,
    },
    /// MUL.W / MLA / MLS (32-bit result, never sets flags).
    MulW {
        op: MulOp,
        rd: u8,
        rn: u8,
        rm: u8,
        /// Accumulator (unused for MUL, where it is encoded as 15).
        ra: u8,
    },
    /// SMULL / UMULL / SMLAL / UMLAL / UMAAL (64-bit result in RdHi:RdLo).
    LongMul {
        op: LongMulOp,
        rdlo: u8,
        rdhi: u8,
        rn: u8,
        rm: u8,
    },
    /// LDM{IA,DB}.W Rn{!}, {list} — includes POP.W (LDMIA SP!). A PC in
    /// the list is an interworking branch (LoadWritePC).
    LdmW {
        rn: u8,
        register_list: u16,
        wback: bool,
        decrement_before: bool,
    },
    /// STM{IA,DB}.W Rn{!}, {list} — includes PUSH.W (STMDB SP!).
    StmW {
        rn: u8,
        register_list: u16,
        wback: bool,
        decrement_before: bool,
    },
    /// LDRD / STRD (immediate). `imm` is the signed byte offset
    /// (imm8 * 4 with U applied); addressing as for [`DecodedInsn::LoadStoreImm`].
    LoadStoreDual {
        load: bool,
        rt: u8,
        rt2: u8,
        rn: u8,
        imm: i32,
        index: bool,
        wback: bool,
    },
    /// LDRD Rt, Rt2, `[PC, #±imm]` — base is Align(PC, 4).
    LdrdLiteral {
        rt: u8,
        rt2: u8,
        imm: i32,
    },
    /// LDREX{B,H} / LDAEX{B,H}: load and mark the address exclusive in the
    /// local monitor. `imm` (word form only) is the byte offset.
    LoadExclusive {
        size: AccessSize,
        rt: u8,
        rn: u8,
        imm: u16,
        acquire: bool,
    },
    /// STREX{B,H} / STLEX{B,H}: store if the local monitor holds the
    /// address; Rd = 0 on success, 1 on failure.
    StoreExclusive {
        size: AccessSize,
        rd: u8,
        rt: u8,
        rn: u8,
        imm: u16,
        release: bool,
    },
    /// LDA / LDAB / LDAH (load-acquire; a plain load in this model).
    LoadAcquire {
        size: AccessSize,
        rt: u8,
        rn: u8,
    },
    /// STL / STLB / STLH (store-release; a plain store in this model).
    StoreRelease {
        size: AccessSize,
        rt: u8,
        rn: u8,
    },
    /// CLREX — clear the local exclusive monitor.
    Clrex,
    /// TBB `[Rn, Rm]` / TBH `[Rn, Rm, LSL #1]`.
    TableBranch {
        half: bool,
        rn: u8,
        rm: u8,
    },
    /// TT / TTT / TTA / TTAT Rd, Rn (Test Target). `unpriv` = T bit,
    /// `alt` = A bit.
    Tt {
        rd: u8,
        rn: u8,
        unpriv: bool,
        alt: bool,
    },
    /// 32-bit hint (NOP.W / YIELD.W / WFE.W / WFI.W / SEV.W; unallocated
    /// hint numbers execute as NOP.W).
    HintW {
        op: HintOp,
    },
    /// SSAT Rd, #sat, Rn{, shift} (`sat` = 1..=32).
    Ssat {
        rd: u8,
        rn: u8,
        sat: u8,
        shift_type: ShiftType,
        shift_amount: u8,
    },
    /// USAT Rd, #sat, Rn{, shift} (`sat` = 0..=31).
    Usat {
        rd: u8,
        rn: u8,
        sat: u8,
        shift_type: ShiftType,
        shift_amount: u8,
    },
    /// DSP extension instruction (parallel add/subtract, saturating
    /// arithmetic, SEL/USAD8/PKH/SXTB16 family and the DSP multiplies);
    /// see `mainline::dsp`.
    Dsp(super::dsp::DspInsn),

    /// Residual coprocessor-space stub: LDC/STC on the non-FP
    /// coprocessors and the `op1 = 00000x` / `11xxxx` rows of the non-FP
    /// coprocessor space. Every CP10/CP11 word decodes to a VFP variant or
    /// `Undefined` (see `mainline::fp`; VLSTM / VLLDM are UNDEFINED without the
    /// Security Extension).
    ///
    /// Register transfers / data processing on the *non-FP* coprocessors
    /// (MCR/MRC/MCRR/MRRC/CDP and their `2` forms) are decoded losslessly
    /// into [`DecodedInsn::Mcr`] and friends instead (Phase R-4 coproc
    /// Step 0). The profile supplies SoC-specific coprocessor wiring.
    ///
    /// Execution is a silent no-op: any destination register listed in
    /// `rt` / `rt2` is overwritten with zero (the "no-op result" of the
    /// MRRC/MRC-shaped FP forms). Side-effect-only encodings leave both
    /// fields as `None`. The stub is **not** gated on CPACR (KNOWN
    /// LIMITATION, unchanged from R-2): real Cortex-M33 raises NOCP for a
    /// disabled coprocessor and UNDEFINSTR for LDC/STC to a non-FP
    /// coprocessor (the M33 coprocessor interface has no LDC/STC).
    CoprocStub {
        rt: Option<u8>,
        rt2: Option<u8>,
    },

    // --- Coprocessor register transfer / data processing (non-FP CPs) ---
    //
    // Lossless decode of the ARMv8-M coprocessor instructions routed to
    // the Cortex-M33 external coprocessor interface. Every encoded field
    // is kept so the executor can dispatch by `coproc` number (see
    // the SoC coprocessor interface). `two` is the encoding's hw1[12] bit:
    // `false` for
    // MCR/MRC/MCRR/MRRC/CDP (0xEx prefix), `true` for the `2` variants
    // MCR2/MRC2/MCRR2/MRRC2/CDP2 (0xFx prefix). CP10/CP11 never decode
    // into these variants — that space belongs to the FPU (`decode_vfp`
    // for T = 0, `fp::decode_t1` for T = 1).
    /// MCR{2} p`<coproc>`, #opc1, Rt, CRn, CRm, #opc2 — core register → CP.
    Mcr {
        two: bool,
        coproc: u8,
        opc1: u8, // 3 bits
        crn: u8,
        rt: u8,
        opc2: u8, // 3 bits
        crm: u8,
    },
    /// MRC{2} p`<coproc>`, #opc1, Rt, CRn, CRm, #opc2 — CP → core register.
    /// `rt == 15` is the `APSR_nzcv` form: bits `[31:28]` of the transferred
    /// value are written to APSR.NZCV instead of a general register.
    Mrc {
        two: bool,
        coproc: u8,
        opc1: u8, // 3 bits
        crn: u8,
        rt: u8,
        opc2: u8, // 3 bits
        crm: u8,
    },
    /// MCRR{2} p`<coproc>`, #opc1, Rt, Rt2, CRm — two core registers → CP.
    Mcrr {
        two: bool,
        coproc: u8,
        opc1: u8, // 4 bits
        rt: u8,
        rt2: u8,
        crm: u8,
    },
    /// MRRC{2} p`<coproc>`, #opc1, Rt, Rt2, CRm — CP → two core registers.
    Mrrc {
        two: bool,
        coproc: u8,
        opc1: u8, // 4 bits
        rt: u8,
        rt2: u8,
        crm: u8,
    },
    /// CDP{2} p`<coproc>`, #opc1, CRd, CRn, CRm, #opc2 — CP-internal data
    /// processing; no core register is read or written.
    Cdp {
        two: bool,
        coproc: u8,
        opc1: u8, // 4 bits
        crd: u8,
        crn: u8,
        crm: u8,
        opc2: u8, // 3 bits
    },

    /// Secure VLSTM / VLLDM, with their own FP context gate.
    Vlazy {
        load: bool,
        rn: u8,
    },
    // --- FPv5-SP single-precision VFP subset (FPU PoC step F1) ---
    //
    // The F1-F5 single-precision core. CP11 (double-precision) variants of
    // the same shapes decode as `Undefined` (FPv5-SP is single-only); the
    // FPv5-SP-D16 completeness variants follow further down, and no
    // CP10/CP11 word is left on `CoprocStub` (see `decode_vfp` /
    // `mainline::fp`). Every VFP instruction is gated on
    // `CPACR.CP10` at execution time.
    /// VMOV between an ARM core register and a single-precision register.
    /// `to_arm == true`: `Rt <- Sn`; `false`: `Sn <- Rt`. Bit-exact copy.
    VmovSingleReg {
        to_arm: bool,
        sn: u8,
        rt: u8,
    },
    /// VLDR.32 Sd, `[Rn, #+/-imm8*4]` (Rn==15 → PC-relative literal).
    Vldr {
        sd: u8,
        rn: u8,
        imm: i32,
    },
    /// VSTR.32 Sd, `[Rn, #+/-imm8*4]`.
    Vstr {
        sd: u8,
        rn: u8,
        imm: i32,
    },
    /// VADD.F32 Sd, Sn, Sm (single-precision add).
    VaddF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VSUB.F32 Sd, Sn, Sm (single-precision subtract).
    VsubF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VMUL.F32 Sd, Sn, Sm (single-precision multiply).
    VmulF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VDIV.F32 Sd, Sn, Sm (single-precision divide).
    VdivF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VMOV.F32 Sd, #imm — VFP modified immediate already expanded to its
    /// 32-bit bit pattern by `vfp_expand_imm32`.
    VmovImmF32 {
        sd: u8,
        imm32: u32,
    },
    /// VMRS Rt, FPSCR (raw 32-bit read of FPSCR into a core register).
    /// `rt == 15` is the `VMRS APSR_nzcv, FPSCR` form (F3): execute transfers
    /// FPSCR.NZCV into the APSR condition flags instead of writing a GPR.
    Vmrs {
        rt: u8,
    },
    /// VMSR FPSCR, Rt (raw 32-bit write of a core register into FPSCR).
    Vmsr {
        rt: u8,
    },
    /// VCMP{E}.F32 — compare Sd against Sm (or +0.0 when `with_zero`),
    /// updating FPSCR.NZCV. `signaling` distinguishes VCMPE (E=1), which also
    /// raises the Invalid Operation exception (FPSCR.IOC) for quiet NaNs.
    VcmpF32 {
        sd: u8,
        sm: u8,
        with_zero: bool,
        signaling: bool,
    },
    /// VCVT.S32.F32 / VCVT.U32.F32 Sd, Sm — convert the f32 in `sm` to an
    /// integer stored (as a bit pattern) in `sd`, round-toward-zero,
    /// saturating, NaN→0. `signed` selects i32 (true) vs u32 (false). Only the
    /// RTZ form (VCVT, op=1) is decoded here; the FPSCR-rounded form (VCVTR,
    /// op=0) is the distinct [`DecodedInsn::VcvtF32ToIntRm`]. Sets IOC on
    /// NaN / saturation, else IXC when inexact.
    VcvtF32ToInt {
        sd: u8,
        sm: u8,
        signed: bool,
    },
    /// VCVT.F32.S32 / VCVT.F32.U32 Sd, Sm — convert the integer bit pattern in
    /// `sm` to an f32 in `sd`, rounded per FPSCR.RMode. `signed` selects i32 (true)
    /// vs u32 (false) interpretation of the source.
    VcvtIntToF32 {
        sd: u8,
        sm: u8,
        signed: bool,
    },
    /// VMOV.F32 Sd, Sm (register copy) — two-register "other" group, opc2=0000,
    /// op=0. A bit-exact copy of the source S register (no f32 round-trip), so
    /// NaN payloads and -0.0 survive intact.
    VmovRegF32 {
        sd: u8,
        sm: u8,
    },
    /// VABS.F32 Sd, Sm — two-register "other" group, opc2=0000, op=1. Clears
    /// the sign bit (`Sm & 0x7FFF_FFFF`). Implemented as a pure bit operation,
    /// NOT `f32::abs()`, so a NaN payload is preserved verbatim (KNOWN
    /// LIMITATION of `f32::abs` is canonicalisation, which this avoids).
    VabsF32 {
        sd: u8,
        sm: u8,
    },
    /// VNEG.F32 Sd, Sm — two-register "other" group, opc2=0001, op=0. Flips the
    /// sign bit (`Sm ^ 0x8000_0000`). Pure bit operation (not `f32::neg()`), so
    /// NaN payloads and the +0.0↔-0.0 distinction are preserved bit-exactly.
    VnegF32 {
        sd: u8,
        sm: u8,
    },
    /// VSQRT.F32 Sd, Sm — two-register "other" group, opc2=0001, op=1. Computes
    /// `sqrt(Sm)` rounded per FPSCR.RMode. A negative operand yields the
    /// default NaN and sets FPSCR.IOC.
    VsqrtF32 {
        sd: u8,
        sm: u8,
    },

    // --- F5: three-register multiply-accumulate group --------------------
    //
    // Within the FP three-register data-processing T2 group the opcode
    // bits {23,21,20} (= hw1 & 0x00B0) and op6 (= hw2[6]) select between
    // the *non-fused* family (VMLA/VMLS/VNMUL/VNMLA/VNMLS — product is
    // rounded, then combined with Sd) and the *fused* family
    // (VFMA/VFMS/VFNMA/VFNMS — single rounding via `f32::mul_add`).
    // The execute arms implement the two families differently on purpose
    // (see `execute.rs`): writing the fused arms as `(sn*sm)+sd` would
    // collapse to the non-fused result and lose the distinguishing bit-
    // exact behaviour that real Cortex-M33 firmware relies on.
    /// VMLA.F32 Sd, Sn, Sm (non-fused multiply-accumulate). `Sd = Sd + Sn*Sm`.
    VmlaF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VMLS.F32 Sd, Sn, Sm (non-fused multiply-subtract). `Sd = Sd - Sn*Sm`.
    VmlsF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VNMUL.F32 Sd, Sn, Sm (negated multiply). `Sd = -(Sn*Sm)`.
    VnmulF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VNMLA.F32 Sd, Sn, Sm (negated multiply-accumulate). `Sd = -Sd - Sn*Sm`,
    /// equivalent to `-(Sd + Sn*Sm)`. Non-fused: the product is rounded first.
    VnmlaF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VNMLS.F32 Sd, Sn, Sm (negated multiply-subtract). `Sd = -Sd + Sn*Sm`.
    /// Non-fused.
    VnmlsF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VFMA.F32 Sd, Sn, Sm (fused multiply-accumulate). `Sd = Sd + Sn*Sm` with
    /// a single IEEE-754 rounding via `f32::mul_add` — distinct from VMLA.
    VfmaF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VFMS.F32 Sd, Sn, Sm (fused multiply-subtract). `Sd = Sd - Sn*Sm` fused;
    /// the sign flip happens on Sn before the fused product, per ARM ARM
    /// `FPMulAdd(Sd, FPNeg(Sn), Sm)`.
    VfmsF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VFNMA.F32 Sd, Sn, Sm (negated fused multiply-accumulate).
    /// `Sd = -Sd - Sn*Sm` fused, i.e. `FPMulAdd(-Sd, -Sn, Sm)`.
    VfnmaF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VFNMS.F32 Sd, Sn, Sm (negated fused multiply-subtract).
    /// `Sd = -Sd + Sn*Sm` fused, i.e. `FPMulAdd(-Sd, Sn, Sm)`.
    VfnmsF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },

    // --- FPv5-SP-D16 completeness (see `mainline::fp`) -----------------------
    //
    // D registers only exist as S-register pairs (D<n> = S<2n+1>:S<2n>), so
    // every D-register operand is stored as its S-register index.
    /// VLDR.64 Dd, `[Rn, #+/-imm8*4]` (Rn == 15 → literal). Low word → S(2d).
    Vldr64 {
        dd: u8,
        rn: u8,
        imm: i32,
    },
    /// VSTR.64 Dd, `[Rn, #+/-imm8*4]`.
    Vstr64 {
        dd: u8,
        rn: u8,
        imm: i32,
    },
    /// VLDM{IA,DB} Rn{!}, {list} (VPOP = VLDMIA SP!, FLDMX when `fx`).
    /// `sd`/`count` are the first S register and the number of S registers
    /// (a D list is stored as its S pairs). `add` = IA, else DB. `fx` adds
    /// the FLDMX/FSTMX format word to the base update (never transferred).
    Vldm {
        rn: u8,
        sd: u8,
        count: u8,
        add: bool,
        wback: bool,
        fx: bool,
    },
    /// VSTM{IA,DB} Rn{!}, {list} (VPUSH = VSTMDB SP!, FSTMX when `fx`).
    Vstm {
        rn: u8,
        sd: u8,
        count: u8,
        add: bool,
        wback: bool,
        fx: bool,
    },
    /// VMOV Rt, Rt2, Dm / VMOV Rt, Rt2, Sm, Sm1 (`to_arm`) and the reverse.
    /// `sm` is the first S register (Dm → S(2m)); Rt ↔ S(sm), Rt2 ↔ S(sm+1).
    /// Rt / Rt2 are never SP or PC (UNPREDICTABLE in T32, decoded as
    /// `Undefined`), and differ when `to_arm`.
    Vmov2 {
        to_arm: bool,
        rt: u8,
        rt2: u8,
        sm: u8,
    },
    /// VCVT between single precision and fixed point, in place on `sd`.
    /// `to_fixed`: float → fixed (round towards zero, saturating); else
    /// fixed → float (round to nearest). `size` is 16 or 32 (the low `size`
    /// bits are the fixed-point operand / result, extended to 32 bits).
    VcvtFixed {
        sd: u8,
        to_fixed: bool,
        unsigned: bool,
        size: u8,
        fbits: u8,
    },
    /// Float → 32-bit integer with an explicit rounding mode: VCVTR
    /// (`FpRounding::Fpscr`) and VCVT{A,N,P,M}. Saturating, NaN → 0.
    VcvtF32ToIntRm {
        sd: u8,
        sm: u8,
        signed: bool,
        rmode: FpRounding,
    },
    /// VRINT{R,Z,X,A,N,P,M}.F32 — round to integral in floating point.
    /// `exact` marks VRINTX (differs only by signalling Inexact, FPSCR.IXC).
    VrintF32 {
        sd: u8,
        sm: u8,
        rmode: FpRounding,
        exact: bool,
    },
    /// VCVTB/VCVTT between single and IEEE half precision. `to_half`:
    /// F32 → F16 into Sd's bottom/`top` half (other half kept); else the
    /// bottom/`top` half of Sm → F32.
    VcvtHalf {
        sd: u8,
        sm: u8,
        to_half: bool,
        top: bool,
    },
    /// VSEL`<cond>`.F32 Sd, Sn, Sm — `Sd = cond ? Sn : Sm` (bit-exact copy).
    /// `cond` is the ARM condition code (EQ/VS/GE/GT).
    VselF32 {
        sd: u8,
        sn: u8,
        sm: u8,
        cond: u8,
    },
    /// VMAXNM.F32 (IEEE 754-2008 maxNum).
    VmaxnmF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },
    /// VMINNM.F32 (IEEE 754-2008 minNum).
    VminnmF32 {
        sd: u8,
        sn: u8,
        sm: u8,
    },

    /// FPv5-D16 data processing admitted only by double-precision profiles.
    Fp64(super::fp64::Fp64Insn),

    /// Undefined / not yet decoded instruction.
    Undefined {
        halfword: u16,
    },
}

pub use super::fp::FpRounding;

/// Lightweight discriminator for `DecodedInsn` variants.
///
/// Used as a typed snapshot key (rather than parsing `Debug` output, which
/// silently breaks on rename) and as an exhaustive-match anchor: adding a
/// new variant to `DecodedInsn` forces the `DecodedInsn::kind` match
/// arms below to be updated, which in turn forces dependent CI snapshots
/// to acknowledge the new variant.
///
/// Variants and their order match `DecodedInsn` exactly. `Ord` is derived
/// from declaration order so `BTreeMap<InsnKind, _>` iterates predictably.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum InsnKind {
    LslImm,
    LsrImm,
    AsrImm,
    AddReg3,
    SubReg3,
    AddImm3,
    SubImm3,
    MovsImm8,
    CmpImm8,
    AddImm8,
    SubImm8,
    AndReg,
    EorReg,
    LslReg,
    LsrReg,
    AsrReg,
    AdcReg,
    SbcReg,
    RorReg,
    TstReg,
    RsbImm,
    CmpReg,
    CmnReg,
    OrrReg,
    MulReg,
    BicReg,
    MvnReg,
    AddRegHigh,
    CmpRegHigh,
    MovRegHigh,
    Sxth,
    Sxtb,
    Uxth,
    Uxtb,
    Rev,
    Rev16,
    Revsh,
    StrReg,
    StrhReg,
    StrbReg,
    LdrsbReg,
    LdrReg,
    LdrhReg,
    LdrbReg,
    LdrshReg,
    StrImm,
    LdrImm,
    StrbImm,
    LdrbImm,
    StrhImm,
    LdrhImm,
    StrSpImm,
    LdrSpImm,
    LdrLiteral,
    Adr,
    AddSpImm,
    AddSpSp,
    SubSpSp,
    Ldm,
    Stm,
    Push,
    Pop,
    BranchCond,
    BranchUncond,
    Bx,
    Blx,
    Bxns,
    Blxns,
    Sg,
    Bl,
    BranchCondWide,
    BranchUncondWide,
    Cbz,
    Cbnz,
    Svc,
    Bkpt,
    Nop,
    Yield,
    Wfe,
    Wfi,
    Sev,
    It,
    Cpsie,
    Cpsid,
    Mrs,
    Msr,
    Dmb,
    Dsb,
    Isb,
    MovwImm16,
    MovtImm16,
    AddwImm,
    SubwImm,
    DataProcImm,
    DataProcReg,
    Clz,
    Rbit,
    Sdiv,
    Udiv,
    Bfi,
    Bfc,
    Ubfx,
    Sbfx,
    LoadStoreImm,
    LoadStoreReg,
    LoadStoreLiteral,
    PreloadHint,
    ShiftRegW,
    ExtendW,
    ReverseW,
    MulW,
    LongMul,
    LdmW,
    StmW,
    LoadStoreDual,
    LdrdLiteral,
    LoadExclusive,
    StoreExclusive,
    LoadAcquire,
    StoreRelease,
    Clrex,
    TableBranch,
    Tt,
    HintW,
    Ssat,
    Usat,
    Dsp,
    CoprocStub,
    Mcr,
    Mrc,
    Mcrr,
    Mrrc,
    Cdp,
    VmovSingleReg,
    Vldr,
    Vstr,
    VaddF32,
    VsubF32,
    VmulF32,
    VdivF32,
    VmovImmF32,
    Vmrs,
    Vmsr,
    VcmpF32,
    VcvtF32ToInt,
    VcvtIntToF32,
    VmovRegF32,
    VabsF32,
    VnegF32,
    VsqrtF32,
    VmlaF32,
    VmlsF32,
    VnmulF32,
    VnmlaF32,
    VnmlsF32,
    VfmaF32,
    VfmsF32,
    VfnmaF32,
    VfnmsF32,
    Vldr64,
    Vstr64,
    Vldm,
    Vlazy,
    Vstm,
    Vmov2,
    VcvtFixed,
    VcvtF32ToIntRm,
    VrintF32,
    VcvtHalf,
    VselF32,
    VmaxnmF32,
    VminnmF32,
    Fp64,
    Undefined,
}

impl DecodedInsn {
    /// Discriminator for the variant. See `InsnKind` for why.
    pub fn kind(&self) -> InsnKind {
        match self {
            DecodedInsn::LslImm { .. } => InsnKind::LslImm,
            DecodedInsn::LsrImm { .. } => InsnKind::LsrImm,
            DecodedInsn::AsrImm { .. } => InsnKind::AsrImm,
            DecodedInsn::AddReg3 { .. } => InsnKind::AddReg3,
            DecodedInsn::SubReg3 { .. } => InsnKind::SubReg3,
            DecodedInsn::AddImm3 { .. } => InsnKind::AddImm3,
            DecodedInsn::SubImm3 { .. } => InsnKind::SubImm3,
            DecodedInsn::MovsImm8 { .. } => InsnKind::MovsImm8,
            DecodedInsn::CmpImm8 { .. } => InsnKind::CmpImm8,
            DecodedInsn::AddImm8 { .. } => InsnKind::AddImm8,
            DecodedInsn::SubImm8 { .. } => InsnKind::SubImm8,
            DecodedInsn::AndReg { .. } => InsnKind::AndReg,
            DecodedInsn::EorReg { .. } => InsnKind::EorReg,
            DecodedInsn::LslReg { .. } => InsnKind::LslReg,
            DecodedInsn::LsrReg { .. } => InsnKind::LsrReg,
            DecodedInsn::AsrReg { .. } => InsnKind::AsrReg,
            DecodedInsn::AdcReg { .. } => InsnKind::AdcReg,
            DecodedInsn::SbcReg { .. } => InsnKind::SbcReg,
            DecodedInsn::RorReg { .. } => InsnKind::RorReg,
            DecodedInsn::TstReg { .. } => InsnKind::TstReg,
            DecodedInsn::RsbImm { .. } => InsnKind::RsbImm,
            DecodedInsn::CmpReg { .. } => InsnKind::CmpReg,
            DecodedInsn::CmnReg { .. } => InsnKind::CmnReg,
            DecodedInsn::OrrReg { .. } => InsnKind::OrrReg,
            DecodedInsn::MulReg { .. } => InsnKind::MulReg,
            DecodedInsn::BicReg { .. } => InsnKind::BicReg,
            DecodedInsn::MvnReg { .. } => InsnKind::MvnReg,
            DecodedInsn::AddRegHigh { .. } => InsnKind::AddRegHigh,
            DecodedInsn::CmpRegHigh { .. } => InsnKind::CmpRegHigh,
            DecodedInsn::MovRegHigh { .. } => InsnKind::MovRegHigh,
            DecodedInsn::Sxth { .. } => InsnKind::Sxth,
            DecodedInsn::Sxtb { .. } => InsnKind::Sxtb,
            DecodedInsn::Uxth { .. } => InsnKind::Uxth,
            DecodedInsn::Uxtb { .. } => InsnKind::Uxtb,
            DecodedInsn::Rev { .. } => InsnKind::Rev,
            DecodedInsn::Rev16 { .. } => InsnKind::Rev16,
            DecodedInsn::Revsh { .. } => InsnKind::Revsh,
            DecodedInsn::StrReg { .. } => InsnKind::StrReg,
            DecodedInsn::StrhReg { .. } => InsnKind::StrhReg,
            DecodedInsn::StrbReg { .. } => InsnKind::StrbReg,
            DecodedInsn::LdrsbReg { .. } => InsnKind::LdrsbReg,
            DecodedInsn::LdrReg { .. } => InsnKind::LdrReg,
            DecodedInsn::LdrhReg { .. } => InsnKind::LdrhReg,
            DecodedInsn::LdrbReg { .. } => InsnKind::LdrbReg,
            DecodedInsn::LdrshReg { .. } => InsnKind::LdrshReg,
            DecodedInsn::StrImm { .. } => InsnKind::StrImm,
            DecodedInsn::LdrImm { .. } => InsnKind::LdrImm,
            DecodedInsn::StrbImm { .. } => InsnKind::StrbImm,
            DecodedInsn::LdrbImm { .. } => InsnKind::LdrbImm,
            DecodedInsn::StrhImm { .. } => InsnKind::StrhImm,
            DecodedInsn::LdrhImm { .. } => InsnKind::LdrhImm,
            DecodedInsn::StrSpImm { .. } => InsnKind::StrSpImm,
            DecodedInsn::LdrSpImm { .. } => InsnKind::LdrSpImm,
            DecodedInsn::LdrLiteral { .. } => InsnKind::LdrLiteral,
            DecodedInsn::Adr { .. } => InsnKind::Adr,
            DecodedInsn::AddSpImm { .. } => InsnKind::AddSpImm,
            DecodedInsn::AddSpSp { .. } => InsnKind::AddSpSp,
            DecodedInsn::SubSpSp { .. } => InsnKind::SubSpSp,
            DecodedInsn::Ldm { .. } => InsnKind::Ldm,
            DecodedInsn::Stm { .. } => InsnKind::Stm,
            DecodedInsn::Push { .. } => InsnKind::Push,
            DecodedInsn::Pop { .. } => InsnKind::Pop,
            DecodedInsn::BranchCond { .. } => InsnKind::BranchCond,
            DecodedInsn::BranchUncond { .. } => InsnKind::BranchUncond,
            DecodedInsn::Bx { .. } => InsnKind::Bx,
            DecodedInsn::Blx { .. } => InsnKind::Blx,
            DecodedInsn::Bxns { .. } => InsnKind::Bxns,
            DecodedInsn::Blxns { .. } => InsnKind::Blxns,
            DecodedInsn::Sg => InsnKind::Sg,
            DecodedInsn::Bl { .. } => InsnKind::Bl,
            DecodedInsn::BranchCondWide { .. } => InsnKind::BranchCondWide,
            DecodedInsn::BranchUncondWide { .. } => InsnKind::BranchUncondWide,
            DecodedInsn::Cbz { .. } => InsnKind::Cbz,
            DecodedInsn::Cbnz { .. } => InsnKind::Cbnz,
            DecodedInsn::Svc { .. } => InsnKind::Svc,
            DecodedInsn::Bkpt { .. } => InsnKind::Bkpt,
            DecodedInsn::Nop => InsnKind::Nop,
            DecodedInsn::Yield => InsnKind::Yield,
            DecodedInsn::Wfe => InsnKind::Wfe,
            DecodedInsn::Wfi => InsnKind::Wfi,
            DecodedInsn::Sev => InsnKind::Sev,
            DecodedInsn::It { .. } => InsnKind::It,
            DecodedInsn::Cpsie => InsnKind::Cpsie,
            DecodedInsn::Cpsid => InsnKind::Cpsid,
            // FAULTMASK / combined variants share kind buckets with their
            // PRIMASK siblings; the InsnKind discriminator is only used
            // for ISA-spec property-check grouping, not for execution.
            DecodedInsn::CpsieF | DecodedInsn::CpsieIf => InsnKind::Cpsie,
            DecodedInsn::CpsidF | DecodedInsn::CpsidIf => InsnKind::Cpsid,
            DecodedInsn::Mrs { .. } => InsnKind::Mrs,
            DecodedInsn::Msr { .. } => InsnKind::Msr,
            DecodedInsn::Dmb => InsnKind::Dmb,
            DecodedInsn::Dsb => InsnKind::Dsb,
            DecodedInsn::Isb => InsnKind::Isb,
            DecodedInsn::MovwImm16 { .. } => InsnKind::MovwImm16,
            DecodedInsn::MovtImm16 { .. } => InsnKind::MovtImm16,
            DecodedInsn::AddwImm { .. } => InsnKind::AddwImm,
            DecodedInsn::SubwImm { .. } => InsnKind::SubwImm,
            DecodedInsn::DataProcImm { .. } => InsnKind::DataProcImm,
            DecodedInsn::DataProcReg { .. } => InsnKind::DataProcReg,
            DecodedInsn::Clz { .. } => InsnKind::Clz,
            DecodedInsn::Rbit { .. } => InsnKind::Rbit,
            DecodedInsn::Sdiv { .. } => InsnKind::Sdiv,
            DecodedInsn::Udiv { .. } => InsnKind::Udiv,
            DecodedInsn::Bfi { .. } => InsnKind::Bfi,
            DecodedInsn::Bfc { .. } => InsnKind::Bfc,
            DecodedInsn::Ubfx { .. } => InsnKind::Ubfx,
            DecodedInsn::Sbfx { .. } => InsnKind::Sbfx,
            DecodedInsn::LoadStoreImm { .. } => InsnKind::LoadStoreImm,
            DecodedInsn::LoadStoreReg { .. } => InsnKind::LoadStoreReg,
            DecodedInsn::LoadStoreLiteral { .. } => InsnKind::LoadStoreLiteral,
            DecodedInsn::PreloadHint => InsnKind::PreloadHint,
            DecodedInsn::ShiftRegW { .. } => InsnKind::ShiftRegW,
            DecodedInsn::ExtendW { .. } => InsnKind::ExtendW,
            DecodedInsn::ReverseW { .. } => InsnKind::ReverseW,
            DecodedInsn::MulW { .. } => InsnKind::MulW,
            DecodedInsn::LongMul { .. } => InsnKind::LongMul,
            DecodedInsn::LdmW { .. } => InsnKind::LdmW,
            DecodedInsn::StmW { .. } => InsnKind::StmW,
            DecodedInsn::LoadStoreDual { .. } => InsnKind::LoadStoreDual,
            DecodedInsn::LdrdLiteral { .. } => InsnKind::LdrdLiteral,
            DecodedInsn::LoadExclusive { .. } => InsnKind::LoadExclusive,
            DecodedInsn::StoreExclusive { .. } => InsnKind::StoreExclusive,
            DecodedInsn::LoadAcquire { .. } => InsnKind::LoadAcquire,
            DecodedInsn::StoreRelease { .. } => InsnKind::StoreRelease,
            DecodedInsn::Clrex => InsnKind::Clrex,
            DecodedInsn::TableBranch { .. } => InsnKind::TableBranch,
            DecodedInsn::Tt { .. } => InsnKind::Tt,
            DecodedInsn::HintW { .. } => InsnKind::HintW,
            DecodedInsn::Ssat { .. } => InsnKind::Ssat,
            DecodedInsn::Usat { .. } => InsnKind::Usat,
            DecodedInsn::Dsp(_) => InsnKind::Dsp,
            DecodedInsn::CoprocStub { .. } => InsnKind::CoprocStub,
            DecodedInsn::Mcr { .. } => InsnKind::Mcr,
            DecodedInsn::Mrc { .. } => InsnKind::Mrc,
            DecodedInsn::Mcrr { .. } => InsnKind::Mcrr,
            DecodedInsn::Mrrc { .. } => InsnKind::Mrrc,
            DecodedInsn::Cdp { .. } => InsnKind::Cdp,
            DecodedInsn::VmovSingleReg { .. } => InsnKind::VmovSingleReg,
            DecodedInsn::Vldr { .. } => InsnKind::Vldr,
            DecodedInsn::Vstr { .. } => InsnKind::Vstr,
            DecodedInsn::VaddF32 { .. } => InsnKind::VaddF32,
            DecodedInsn::VsubF32 { .. } => InsnKind::VsubF32,
            DecodedInsn::VmulF32 { .. } => InsnKind::VmulF32,
            DecodedInsn::VdivF32 { .. } => InsnKind::VdivF32,
            DecodedInsn::VmovImmF32 { .. } => InsnKind::VmovImmF32,
            DecodedInsn::Vmrs { .. } => InsnKind::Vmrs,
            DecodedInsn::Vmsr { .. } => InsnKind::Vmsr,
            DecodedInsn::VcmpF32 { .. } => InsnKind::VcmpF32,
            DecodedInsn::VcvtF32ToInt { .. } => InsnKind::VcvtF32ToInt,
            DecodedInsn::VcvtIntToF32 { .. } => InsnKind::VcvtIntToF32,
            DecodedInsn::VmovRegF32 { .. } => InsnKind::VmovRegF32,
            DecodedInsn::VabsF32 { .. } => InsnKind::VabsF32,
            DecodedInsn::VnegF32 { .. } => InsnKind::VnegF32,
            DecodedInsn::VsqrtF32 { .. } => InsnKind::VsqrtF32,
            DecodedInsn::VmlaF32 { .. } => InsnKind::VmlaF32,
            DecodedInsn::VmlsF32 { .. } => InsnKind::VmlsF32,
            DecodedInsn::VnmulF32 { .. } => InsnKind::VnmulF32,
            DecodedInsn::VnmlaF32 { .. } => InsnKind::VnmlaF32,
            DecodedInsn::VnmlsF32 { .. } => InsnKind::VnmlsF32,
            DecodedInsn::VfmaF32 { .. } => InsnKind::VfmaF32,
            DecodedInsn::VfmsF32 { .. } => InsnKind::VfmsF32,
            DecodedInsn::VfnmaF32 { .. } => InsnKind::VfnmaF32,
            DecodedInsn::VfnmsF32 { .. } => InsnKind::VfnmsF32,
            DecodedInsn::Vldr64 { .. } => InsnKind::Vldr64,
            DecodedInsn::Vstr64 { .. } => InsnKind::Vstr64,
            DecodedInsn::Vlazy { .. } => InsnKind::Vlazy,
            DecodedInsn::Vldm { .. } => InsnKind::Vldm,
            DecodedInsn::Vstm { .. } => InsnKind::Vstm,
            DecodedInsn::Vmov2 { .. } => InsnKind::Vmov2,
            DecodedInsn::VcvtFixed { .. } => InsnKind::VcvtFixed,
            DecodedInsn::VcvtF32ToIntRm { .. } => InsnKind::VcvtF32ToIntRm,
            DecodedInsn::VrintF32 { .. } => InsnKind::VrintF32,
            DecodedInsn::VcvtHalf { .. } => InsnKind::VcvtHalf,
            DecodedInsn::VselF32 { .. } => InsnKind::VselF32,
            DecodedInsn::VmaxnmF32 { .. } => InsnKind::VmaxnmF32,
            DecodedInsn::VminnmF32 { .. } => InsnKind::VminnmF32,
            DecodedInsn::Fp64(_) => InsnKind::Fp64,
            DecodedInsn::Undefined { .. } => InsnKind::Undefined,
        }
    }
}

/// ALU operation selector for 32-bit Thumb-2 data processing variants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataProcOp {
    And,
    Bic,
    Orr,
    Orn,
    Eor,
    Add,
    Adc,
    Sbc,
    Sub,
    Rsb,
    Mov, // ORR with Rn=15
    Mvn, // ORN with Rn=15
    Tst, // AND with Rd=15, S=1
    Teq, // EOR with Rd=15, S=1
    Cmp, // SUB with Rd=15, S=1
    Cmn, // ADD with Rd=15, S=1
}

/// Shift operation for Thumb-2 shifted-register data processing and
/// shift-immediate instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShiftType {
    Lsl,
    Lsr,
    Asr,
    Ror,
    /// Rotate right with extend by one bit (C -> bit 31, bit 0 -> C).
    /// Only produced by `DecodeImmShift(0b11, 0)`; the amount is ignored.
    Rrx,
}

/// `DecodeImmShift` resolved at decode time. Only the amounts an immediate
/// can encode exist, so the executor needs none of the register-shift cases
/// (amount 0 keeping C, amounts of 32 and above).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImmShift {
    /// LSL #0: the operand is Rm and the carry-out is APSR.C.
    None,
    /// 1..=31
    Lsl(u8),
    /// 1..=32 (imm5 = 0 encodes 32)
    Lsr(u8),
    /// 1..=32 (imm5 = 0 encodes 32)
    Asr(u8),
    /// 1..=31 (imm5 = 0 encodes RRX)
    Ror(u8),
    Rrx,
}

impl ImmShift {
    fn decode(type_bits: u8, imm5: u8) -> Self {
        match (type_bits & 3, imm5) {
            (0, 0) => Self::None,
            (0, n) => Self::Lsl(n),
            (1, 0) => Self::Lsr(32),
            (1, n) => Self::Lsr(n),
            (2, 0) => Self::Asr(32),
            (2, n) => Self::Asr(n),
            (3, 0) => Self::Rrx,
            (3, n) => Self::Ror(n),
            _ => unreachable!(),
        }
    }
}

/// Extend operation for [`DecodedInsn::ExtendW`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtendOp {
    Sxtb,
    Sxth,
    Uxtb,
    Uxth,
}

/// Byte-reverse operation for [`DecodedInsn::ReverseW`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReverseOp {
    Rev,
    Rev16,
    Revsh,
}

/// 32-bit multiply operation for [`DecodedInsn::MulW`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MulOp {
    Mul,
    Mla,
    Mls,
}

/// Long multiply operation for [`DecodedInsn::LongMul`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LongMulOp {
    Smull,
    Umull,
    Smlal,
    Umlal,
    Umaal,
}

/// Access size of the exclusive / acquire-release loads and stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessSize {
    Byte,
    Half,
    Word,
}

impl AccessSize {
    /// Size in bytes.
    pub fn bytes(self) -> u32 {
        match self {
            AccessSize::Byte => 1,
            AccessSize::Half => 2,
            AccessSize::Word => 4,
        }
    }
}

/// Hint selector for [`DecodedInsn::HintW`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintOp {
    Nop,
    Yield,
    Wfe,
    Wfi,
    Sev,
}

/// Load/store operation selector for Thumb-2 32-bit load/store single.
/// The enum discriminates both the direction (load vs store) and the
/// access size (byte/halfword/word) + sign-extension for loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadStoreOp {
    Ldr,   // LDR.W (word)
    Str,   // STR.W (word)
    Ldrb,  // LDRB.W (zero-extend byte)
    Strb,  // STRB.W
    Ldrh,  // LDRH.W (zero-extend halfword)
    Strh,  // STRH.W
    Ldrsb, // LDRSB.W (sign-extend byte)
    Ldrsh, // LDRSH.W (sign-extend halfword)
}

/// ARMv8-M `DecodeImmShift(type, imm5)` pseudocode.
///
/// Returns `(ShiftType, actual shift amount)`. The imm5 == 0 special cases
/// are applied: LSL #0 keeps shift 0, LSR/ASR #0 become 32, ROR #0 is
/// RRX (amount 1).
pub fn decode_imm_shift(type_bits: u8, imm5: u8) -> (ShiftType, u8) {
    match type_bits & 0x3 {
        0b00 => (ShiftType::Lsl, imm5),
        0b01 => (ShiftType::Lsr, if imm5 == 0 { 32 } else { imm5 }),
        0b10 => (ShiftType::Asr, if imm5 == 0 { 32 } else { imm5 }),
        0b11 if imm5 == 0 => (ShiftType::Rrx, 1),
        0b11 => (ShiftType::Ror, imm5),
        _ => unreachable!(),
    }
}

impl DecodedInsn {
    /// Instruction width in bytes (2 for 16-bit, 4 for 32-bit).
    pub fn width(&self) -> u32 {
        match self {
            DecodedInsn::Bl { .. }
            | DecodedInsn::BranchCondWide { .. }
            | DecodedInsn::BranchUncondWide { .. }
            | DecodedInsn::Mrs { .. }
            | DecodedInsn::Msr { .. }
            | DecodedInsn::Dmb
            | DecodedInsn::Dsb
            | DecodedInsn::Isb
            | DecodedInsn::MovwImm16 { .. }
            | DecodedInsn::MovtImm16 { .. }
            | DecodedInsn::AddwImm { .. }
            | DecodedInsn::SubwImm { .. }
            | DecodedInsn::DataProcImm { .. }
            | DecodedInsn::DataProcReg { .. }
            | DecodedInsn::Clz { .. }
            | DecodedInsn::Rbit { .. }
            | DecodedInsn::Sdiv { .. }
            | DecodedInsn::Udiv { .. }
            | DecodedInsn::Bfi { .. }
            | DecodedInsn::Bfc { .. }
            | DecodedInsn::Ubfx { .. }
            | DecodedInsn::Sbfx { .. }
            | DecodedInsn::LoadStoreImm { .. }
            | DecodedInsn::LoadStoreReg { .. }
            | DecodedInsn::LoadStoreLiteral { .. }
            | DecodedInsn::PreloadHint
            | DecodedInsn::ShiftRegW { .. }
            | DecodedInsn::ExtendW { .. }
            | DecodedInsn::ReverseW { .. }
            | DecodedInsn::MulW { .. }
            | DecodedInsn::LongMul { .. }
            | DecodedInsn::LdmW { .. }
            | DecodedInsn::StmW { .. }
            | DecodedInsn::LoadStoreDual { .. }
            | DecodedInsn::LdrdLiteral { .. }
            | DecodedInsn::LoadExclusive { .. }
            | DecodedInsn::StoreExclusive { .. }
            | DecodedInsn::LoadAcquire { .. }
            | DecodedInsn::StoreRelease { .. }
            | DecodedInsn::Clrex
            | DecodedInsn::TableBranch { .. }
            | DecodedInsn::Tt { .. }
            | DecodedInsn::HintW { .. }
            | DecodedInsn::Ssat { .. }
            | DecodedInsn::Usat { .. }
            | DecodedInsn::Dsp(_)
            | DecodedInsn::CoprocStub { .. }
            | DecodedInsn::Mcr { .. }
            | DecodedInsn::Mrc { .. }
            | DecodedInsn::Mcrr { .. }
            | DecodedInsn::Mrrc { .. }
            | DecodedInsn::Cdp { .. }
            | DecodedInsn::VmovSingleReg { .. }
            | DecodedInsn::Vldr { .. }
            | DecodedInsn::Vstr { .. }
            | DecodedInsn::VaddF32 { .. }
            | DecodedInsn::VsubF32 { .. }
            | DecodedInsn::VmulF32 { .. }
            | DecodedInsn::VdivF32 { .. }
            | DecodedInsn::VmovImmF32 { .. }
            | DecodedInsn::Vmrs { .. }
            | DecodedInsn::Vmsr { .. }
            | DecodedInsn::VcmpF32 { .. }
            | DecodedInsn::VcvtF32ToInt { .. }
            | DecodedInsn::VcvtIntToF32 { .. }
            | DecodedInsn::VmovRegF32 { .. }
            | DecodedInsn::VabsF32 { .. }
            | DecodedInsn::VnegF32 { .. }
            | DecodedInsn::VsqrtF32 { .. }
            | DecodedInsn::VmlaF32 { .. }
            | DecodedInsn::VmlsF32 { .. }
            | DecodedInsn::VnmulF32 { .. }
            | DecodedInsn::VnmlaF32 { .. }
            | DecodedInsn::VnmlsF32 { .. }
            | DecodedInsn::VfmaF32 { .. }
            | DecodedInsn::VfmsF32 { .. }
            | DecodedInsn::VfnmaF32 { .. }
            | DecodedInsn::VfnmsF32 { .. }
            | DecodedInsn::Vldr64 { .. }
            | DecodedInsn::Vstr64 { .. }
            | DecodedInsn::Vlazy { .. }
            | DecodedInsn::Vldm { .. }
            | DecodedInsn::Vstm { .. }
            | DecodedInsn::Vmov2 { .. }
            | DecodedInsn::VcvtFixed { .. }
            | DecodedInsn::VcvtF32ToIntRm { .. }
            | DecodedInsn::VrintF32 { .. }
            | DecodedInsn::VcvtHalf { .. }
            | DecodedInsn::Sg
            | DecodedInsn::VselF32 { .. }
            | DecodedInsn::VmaxnmF32 { .. }
            | DecodedInsn::VminnmF32 { .. }
            | DecodedInsn::Fp64(_) => 4,
            _ => 2,
        }
    }
}

/// Check if a halfword is a 32-bit instruction prefix.
///
/// Per ARMv8-M: top 5 bits == 0b11101, 0b11110, or 0b11111.
pub fn is_32bit_prefix(hw: u16) -> bool {
    let top5 = hw >> 11;
    top5 == 0b11101 || top5 == 0b11110 || top5 == 0b11111
}

/// Decode one Thumb instruction.
///
/// `hw1` is the first halfword. `hw2` is `Some` if `hw1` is a 32-bit prefix.
pub fn decode(hw1: u16, hw2: Option<u16>) -> Result<DecodedInsn, DecodeError> {
    if is_32bit_prefix(hw1) {
        let hw2 = hw2.ok_or(DecodeError::Need32BitHalfword)?;
        Ok(decode_32bit(hw1, hw2))
    } else {
        Ok(decode_16bit(hw1))
    }
}

/// Decode a 32-bit Thumb-2 instruction. Returns `Undefined` for unknown encodings;
/// the full Thumb-2 encoding space is filled in over Steps 6+.
fn decode_32bit(hw1: u16, hw2: u16) -> DecodedInsn {
    if hw1 == 0xe97f && hw2 == 0xe97f {
        return DecodedInsn::Sg;
    }
    let op1 = (hw1 >> 11) & 0x03;

    // BL label (T1): 11110 S imm10 | 11 J1 1 J2 imm11
    // op1 == 0b10 and bits [15:14] of hw2 == 0b11 and bit 12 of hw2 == 1
    if op1 == 0b10 && (hw2 >> 14) == 0b11 && (hw2 & (1 << 12)) != 0 {
        let s = ((hw1 >> 10) & 1) as u32;
        let imm10 = (hw1 & 0x3FF) as u32;
        let j1 = ((hw2 >> 13) & 1) as u32;
        let j2 = ((hw2 >> 11) & 1) as u32;
        let imm11 = (hw2 & 0x7FF) as u32;
        // I1/I2 = NOT(J1/J2 XOR S)
        let i1 = (!(j1 ^ s)) & 1;
        let i2 = (!(j2 ^ s)) & 1;
        let imm = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
        let offset = sign_extend(imm, 25);
        return DecodedInsn::Bl { offset };
    }

    let combined = ((hw1 as u32) << 16) | hw2 as u32;

    // MRS Rd, spec_reg: 11110011 1110 1111 1000 dddd ssssssss
    if (combined >> 20) == 0xF3E && (hw2 >> 12) == 0x8 {
        let rd = ((hw2 >> 8) & 0xF) as u8;
        let sysm = (hw2 & 0xFF) as u8;
        return DecodedInsn::Mrs { rd, sysm };
    }

    // MSR spec_reg, Rn: 11110011 1000 nnnn 10(0)0 mask(2) (0)(0) ssssssss.
    // mask = 00 is UNPREDICTABLE, as is mask != 10 outside the APSR
    // forms (SYSm 0..=3); both stay Undefined. `n IN {13, 15}` is
    // UNPREDICTABLE for every form and is refused as well.
    if (combined >> 20) == 0xF38 && (hw2 & 0xF300) == 0x8000 {
        let rn = (hw1 & 0xF) as u8;
        let sysm = (hw2 & 0xFF) as u8;
        let mask = ((hw2 >> 10) & 0x3) as u8;
        if rn == 13 || rn == 15 || mask == 0 || (mask != 0b10 && sysm > 3) {
            return DecodedInsn::Undefined { halfword: hw1 };
        }
        return DecodedInsn::Msr { rn, sysm, mask };
    }

    // DMB / DSB / ISB: hw1 == 0xF3BF and hw2 has barrier prefix (high byte 0x8F).
    // hw1 = 0xF3BF can also appear in B.W T4 encoding when S=0 and imm10=0x3BF;
    // distinguish by checking hw2's high byte rather than treating any non-
    // barrier hw2 as Undefined (which would mis-decode valid B.W T4).
    if hw1 == 0xF3BF && (hw2 & 0xFF00) == 0x8F00 {
        return match hw2 & 0xFFF0 {
            0x8F40 => DecodedInsn::Dsb,
            0x8F50 => DecodedInsn::Dmb,
            0x8F60 => DecodedInsn::Isb,
            // CLREX: hw2 = 1000 1111 0010 (1)(1)(1)(1); the SBO nibble is
            // enforced (the word was Undefined before R-4).
            0x8F20 if hw2 == 0x8F2F => DecodedInsn::Clrex,
            _ => DecodedInsn::Undefined { halfword: hw1 },
        };
    }

    // 32-bit hints (NOP.W/YIELD.W/WFE.W/WFI.W/SEV.W): hw1 = 0xF3AF,
    // hw2 = 10(0)0 (0)000 hint (SBZ bits enforced). Must precede the B.W
    // match, which sees a conditional branch with the reserved cond = 1110
    // (Undefined) for everything else, including SBZ-violating hints.
    if hw1 == 0xF3AF && (hw2 & 0xFF00) == 0x8000 {
        return decode_int::decode_hint(hw2);
    }

    // B.W (wide branch): op1 == 0b10, hw2 bit [15] == 1 and bits [14:12] select
    // the subgroup. We already matched BL (hw2[14:12] = 111) and the
    // miscellaneous control encodings (MRS/MSR/DMB/DSB/ISB) above, so the
    // remaining "branches" subspace is:
    //   T3 conditional:   hw2[14:12] = 100  (bits[15:14]=10, bit12=0)
    //   T4 unconditional: hw2[14:12] = 101  (bits[15:14]=10, bit12=1)
    if op1 == 0b10 && (hw2 >> 14) == 0b10 {
        let s = ((hw1 >> 10) & 1) as u32;
        let j1 = ((hw2 >> 13) & 1) as u32;
        let j2 = ((hw2 >> 11) & 1) as u32;
        let imm11 = (hw2 & 0x7FF) as u32;

        if (hw2 & (1 << 12)) == 0 {
            // T3 — conditional
            let cond = ((hw1 >> 6) & 0x0F) as u8;
            // cond == 1110 (AL) and 1111 are reserved for this encoding
            if cond >= 0b1110 {
                return DecodedInsn::Undefined { halfword: hw1 };
            }
            let imm6 = (hw1 & 0x3F) as u32;
            // Layout: S (1) : J2 (1) : J1 (1) : imm6 (6) : imm11 (11) : 0 (1) = 21 bits
            let imm = (s << 20) | (j2 << 19) | (j1 << 18) | (imm6 << 12) | (imm11 << 1);
            let offset = sign_extend(imm, 21);
            return DecodedInsn::BranchCondWide { cond, offset };
        } else {
            // T4 — unconditional, same sign-extension formula as BL
            let imm10 = (hw1 & 0x3FF) as u32;
            let i1 = (!(j1 ^ s)) & 1;
            let i2 = (!(j2 ^ s)) & 1;
            let imm = (s << 24) | (i1 << 23) | (i2 << 22) | (imm10 << 12) | (imm11 << 1);
            let offset = sign_extend(imm, 25);
            return DecodedInsn::BranchUncondWide { offset };
        }
    }

    // SSAT16/USAT16 (DSP) inside the plain binary immediate group.
    if op1 == 0b10
        && (hw2 & 0x8000) == 0
        && (hw1 & 0x0200) != 0
        && let Some(insn) = dsp::decode_sat16(hw1, hw2)
    {
        return insn;
    }

    // Data processing: 11110 i X op4 S Rn | 0 imm3 Rd imm8
    // X=0: modified immediate, X=1: plain binary immediate
    // hw2 bit 15 must be 0 for these groups.
    if op1 == 0b10 && (hw2 & 0x8000) == 0 {
        let x_bit = (hw1 >> 9) & 1;
        if x_bit == 0 {
            return decode_data_proc_modified_imm(hw1, hw2);
        } else {
            return decode_data_proc_plain_imm(hw1, hw2);
        }
    }

    // Data processing (shifted register): 11101 01 op4 S Rn | 0 imm3 Rd imm2 type Rm
    // hw1 bits [15:9] = 1110101, hw2 bit 15 = 0
    if (hw1 >> 9) == 0b111_0101 && (hw2 & 0x8000) == 0 {
        if let Some(insn) = dsp::decode_pkh(hw1, hw2) {
            return insn;
        }
        return decode_data_proc_shifted_reg(hw1, hw2);
    }

    // Data processing (register): 11111010 1xxx Rm | 1111 Rd mmmm Rm (CLZ, RBIT, etc.)
    if (hw1 >> 8) == 0b1111_1010 && (hw1 & 0x80) != 0 && (hw2 & 0xF000) == 0xF000 {
        if let Some(insn) = dsp::decode_reg_misc(hw1, hw2) {
            return insn;
        }
        if let Some(insn) = decode_int::decode_reverse(hw1, hw2) {
            return insn;
        }
        return decode_data_proc_reg_misc(hw1, hw2);
    }

    // Data processing (register): 11111010 0xxx Rn | 1111 ... — register
    // shifts (LSL/LSR/ASR/ROR.W) and (accumulating) extends.
    if (hw1 >> 8) == 0b1111_1010 && (hw1 & 0x80) == 0 && (hw2 & 0xF000) == 0xF000 {
        if let Some(insn) = dsp::decode_extend16(hw1, hw2) {
            return insn;
        }
        return decode_int::decode_shift_extend_reg(hw1, hw2);
    }

    // Integer divide: 11111011 10x1 Rn | 1111 Rd 1111 Rm
    //   bit 5 of hw1: 0 = SDIV, 1 = UDIV
    //   hw2 must have high nibble = F, mid nibble = F
    if (hw1 & 0xFFD0) == 0xFB90 && (hw2 & 0xF0F0) == 0xF0F0 {
        let rn = (hw1 & 0x0F) as u8;
        let rd = ((hw2 >> 8) & 0x0F) as u8;
        let rm = (hw2 & 0x0F) as u8;
        return if (hw1 & 0x20) == 0 {
            DecodedInsn::Sdiv { rd, rn, rm }
        } else {
            DecodedInsn::Udiv { rd, rn, rm }
        };
    }

    // Multiply / multiply-accumulate: 11111011 0xxx Rn.
    if (hw1 >> 7) == 0b1_1111_0110 {
        if let Some(insn) = dsp::decode_mul(hw1, hw2) {
            return insn;
        }
        return decode_int::decode_mul_acc(hw1, hw2);
    }
    // Long multiply (SDIV/UDIV matched above): 11111011 1xxx Rn.
    if (hw1 >> 7) == 0b1_1111_0111 {
        if let Some(insn) = dsp::decode_long_mul(hw1, hw2) {
            return insn;
        }
        return decode_int::decode_long_mul(hw1, hw2);
    }

    // Load/store multiple, dual, exclusive, table branch: 1110100x xxxx.
    if (hw1 >> 9) == 0b111_0100 {
        return decode_int::decode_ldm_stm_dual_excl(hw1, hw2);
    }

    // Load/store single data item: 11111 00 S U size L Rn (bits [15:9] = 111_1100)
    if (hw1 >> 9) == 0b111_1100 {
        return decode_load_store_single(hw1, hw2);
    }

    // Coprocessor / FPU / Advanced SIMD instruction space (ARMv8-M ARM
    // §A6.3.18). Covers MCR/MRC/MCRR/MRRC/CDP/LDC/STC and all FPU-style
    // transfers (VMSR/VMRS, VMOV between core and FPU regs).
    //
    // Pattern match: top byte is 0xEC..=0xEF or 0xFC..=0xFF, which is
    // exactly `(hw1 & 0xEC00) == 0xEC00`. We've already returned for the
    // overlapping non-coproc encodings above (BL/B.W, MRS/MSR, DMB/DSB
    // /ISB live in 0xF3xx; data-processing modified-imm in 0xF0xx; etc.),
    // so anything left in this bucket is genuinely a coproc-family op.
    if (hw1 & 0xEC00) == 0xEC00 {
        // The coprocessor number lives in hw2[11:8] for every encoding in
        // this space.
        let coproc = (hw2 >> 8) & 0xF;
        if coproc == 0b1010 || coproc == 0b1011 {
            // hw1[12] (T) = 1: the ARMv8 FP data-processing extension
            // (VSEL/VMAXNM/VRINT*/VCVT*) or UNDEFINED; see `fp::decode_t1`.
            if hw1 & 0x1000 != 0 {
                return super::fp::decode_t1(hw1, hw2);
            }
            // CP10/CP11 (single/double FPU) with T = 0: the VFP decoder is
            // total over this space (every word is a VFP variant or
            // `Undefined`).
            return decode_vfp(hw1, hw2);
        }
        // Non-FP coprocessors (RP2350: CP0 GPIOC, CP4/5 DCP, CP7 RCP):
        // lossless MCR/MRC/MCRR/MRRC/CDP decode, LDC/STC & reserved rows
        // stay on the stub.
        return decode_coproc_insn(hw1, hw2).unwrap_or_else(|| decode_coproc_stub(hw1, hw2));
    }

    DecodedInsn::Undefined { halfword: hw1 }
}

/// Decode a T = 0 CP10/CP11 word (FPv5-SP-D16). Total over that space:
/// the F1-F5 single-precision core is decoded here, the load/store space,
/// the CP11 scalar transfers and the remaining two-register group members
/// are delegated to `mainline::fp`, and every reserved / double-precision data-
/// processing shape is `Undefined` (FPv5-SP has no D-pipe).
///
/// Single-precision register numbers use the ARM ARM split-bit layout, so
/// S16-S31 are reconstructed from the high D/N/M bit + the 4-bit V field
/// (`Sx = (V << 1) | bit`). A naive contiguous extraction would alias the
/// upper half of the bank.
/// `VFPExpandImm` for single precision (ARM ARM, "Floating-point modified
/// immediate constants"): expands the 8-bit immediate `abcdefgh` to the
/// 32-bit pattern `a NOT(b) bbbbb cdefgh 0…0` (sign, inverted exponent MSB,
/// five copies of `b`, the low six immediate bits, then 19 zero mantissa
/// bits). Every value produced is an exactly-representable normal `f32`.
fn vfp_expand_imm32(imm8: u8) -> u32 {
    let a = ((imm8 >> 7) & 1) as u32;
    let b = ((imm8 >> 6) & 1) as u32;
    let cdefgh = (imm8 & 0x3F) as u32;
    let mut v = a << 31;
    v |= (b ^ 1) << 30;
    if b == 1 {
        v |= 0x1F << 25; // replicate b into bits 29..25
    }
    v |= cdefgh << 19;
    v
}

fn decode_vfp(hw1: u16, hw2: u16) -> DecodedInsn {
    decode_vfp_core(hw1, hw2).unwrap_or(DecodedInsn::Undefined { halfword: hw1 })
}

/// T = 0 CP10/CP11 decoder behind [`decode_vfp`]; `None` = UNDEFINED.
///
/// Handles the F1-F5 single-precision core inline and routes the
/// FPv5-SP-D16 completeness shapes (extension register load/store, 64-bit
/// and scalar VMOV, VCVTR / VCVTB / VCVTT / VRINT* / fixed-point VCVT) to
/// `mainline::fp`. It is total: every T = 0 CP10/CP11 word becomes a VFP
/// variant or `Undefined` (VLSTM/VLLDM included: Secure-only).
fn decode_vfp_core(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    // T = 0 (0xEx prefix) only: the field checks below ignore hw1[12], so
    // the caller routes T = 1 CP10/CP11 words to `decode_fp_t1` instead.
    debug_assert!(hw1 & 0x1000 == 0);
    let coproc = (hw2 >> 8) & 0xF;
    let double = coproc == 0b1011;

    // --- Extension register load/store (hw1 = 1110 110P UDWL Rn) ---
    // VLDR/VSTR (.32/.64), VLDM/VSTM/VPUSH/VPOP/FLDMX/FSTMX, 64-bit VMOV,
    // VLSTM/VLLDM: see `fp::decode_ldst`.
    if (hw1 & 0x0E00) == 0x0C00 {
        return Some(super::fp::decode_ldst(hw1, hw2));
    }

    // --- Single-register transfer / data-processing (top byte 0xEE) ---
    // hw1[11:8] == 1110 (T = 0 is guaranteed by the caller).
    if (hw1 & 0x0F00) == 0x0E00 {
        let is_transfer = (hw2 & 0x0010) != 0; // hw2[4]
        if is_transfer {
            // CP11 (C = 1): only VMOV.32 Dd[x] <-> Rt exists (fp.rs).
            if double {
                return Some(super::fp::decode_scalar_transfer(hw1, hw2));
            }
            let bits_23_21 = (hw1 >> 5) & 0x7;
            let l = (hw1 >> 4) & 1;
            let rt = ((hw2 >> 12) & 0xF) as u8;

            // VMOV Sn <-> Rt: opc1 (bits[23:21]) == 000.
            if bits_23_21 == 0b000 {
                let vn = (hw1 & 0xF) as u8;
                let n = ((hw2 >> 7) & 1) as u8;
                let sn = (vn << 1) | n;
                return Some(DecodedInsn::VmovSingleReg {
                    to_arm: l == 1,
                    sn,
                    rt,
                });
            }

            // VMRS (L=1) / VMSR (L=0) FPSCR: bits[23:21]==111, reg(hw1[3:0])==0001.
            // VMRS/VMSR are defined only for coproc==1010 (single); CP11
            // transfers were routed to the scalar decoder above.
            if bits_23_21 == 0b111 && (hw1 & 0xF) == 0b0001 {
                return Some(if l == 1 {
                    DecodedInsn::Vmrs { rt }
                } else {
                    DecodedInsn::Vmsr { rt }
                });
            }

            // ARMv8-M VMRS/VMSR only name FPSCR (FPSID/FPEXC do not exist;
            // MVFR0-2 are memory-mapped in the SCS), and the other opc1
            // values are unallocated: UNDEFINED.
            return None;
        }

        // Data-processing three-register arithmetic. The opcode select bits
        // are 23/21/20 (= hw1[7]/[5]/[4]) plus hw2[6] (op6); bit22 (= hw1[6])
        // is the Vd high bit (D), NOT part of the opcode, so it must be masked
        // out before comparing — otherwise an op with a high destination
        // (D=1) is missed. All three-register single-precision ops share the
        // Sd/Sn/Sm split-bit field layout, so they are extracted once.
        //   {23,21,20}=011: VADD (op6=0) / VSUB (op6=1)
        //   {23,21,20}=010, op6=0: VMUL  (op6=1 → VNMUL, decoded below)
        //   {23,21,20}=100, op6=0: VDIV  (op6=1 is UNDEFINED)
        //   {23,21,20}=000: VMLA (op6=0) / VMLS (op6=1)  — non-fused
        //   {23,21,20}=001: VNMLS(op6=0) / VNMLA(op6=1)  — non-fused
        //   {23,21,20}=010, op6=1: VNMUL                  — non-fused
        //   {23,21,20}=101: VFNMS(op6=0) / VFNMA(op6=1)  — fused (mul_add)
        //   {23,21,20}=110: VFMA (op6=0) / VFMS (op6=1)  — fused (mul_add)
        let op6 = (hw2 >> 6) & 1;
        let opc = hw1 & 0x00B0;
        let is_add_sub = opc == 0x0030;
        let is_mul = opc == 0x0020 && op6 == 0;
        let is_nmul = opc == 0x0020 && op6 == 1;
        let is_div = opc == 0x0080 && op6 == 0;
        let is_mla_mls = opc == 0x0000;
        let is_nml = opc == 0x0010; // VNMLA (op6=1) / VNMLS (op6=0)
        let is_fma_fms = opc == 0x00A0; // fused VFMA (op6=0) / VFMS (op6=1)
        let is_fnma_fnms = opc == 0x0090; // fused VFNMS (op6=0) / VFNMA (op6=1)
        let is_three_reg_arith = is_add_sub
            || is_mul
            || is_div
            || is_nmul
            || is_mla_mls
            || is_nml
            || is_fma_fms
            || is_fnma_fnms;
        if is_three_reg_arith {
            if double {
                return Some(DecodedInsn::Undefined { halfword: hw1 });
            }
            let d = ((hw1 >> 6) & 1) as u8;
            let n = ((hw2 >> 7) & 1) as u8;
            let m = ((hw2 >> 5) & 1) as u8;
            let vd = ((hw2 >> 12) & 0xF) as u8;
            let vn = (hw1 & 0xF) as u8;
            let vm = (hw2 & 0xF) as u8;
            let sd = (vd << 1) | d;
            let sn = (vn << 1) | n;
            let sm = (vm << 1) | m;
            return Some(if is_mul {
                DecodedInsn::VmulF32 { sd, sn, sm }
            } else if is_nmul {
                DecodedInsn::VnmulF32 { sd, sn, sm }
            } else if is_div {
                DecodedInsn::VdivF32 { sd, sn, sm }
            } else if is_add_sub {
                if op6 == 0 {
                    DecodedInsn::VaddF32 { sd, sn, sm }
                } else {
                    DecodedInsn::VsubF32 { sd, sn, sm }
                }
            } else if is_mla_mls {
                // opc=0x00, op6=0 → VMLA, op6=1 → VMLS.
                if op6 == 0 {
                    DecodedInsn::VmlaF32 { sd, sn, sm }
                } else {
                    DecodedInsn::VmlsF32 { sd, sn, sm }
                }
            } else if is_nml {
                // opc=0x10, op6=0 → VNMLS, op6=1 → VNMLA.
                // Note the op6 polarity is the OPPOSITE of VMLA/VMLS — easy to
                // mix up, so encoded explicitly here and pinned in the decode
                // tests below against arm-none-eabi-as output (EE10 _A81 / _AC1).
                if op6 == 0 {
                    DecodedInsn::VnmlsF32 { sd, sn, sm }
                } else {
                    DecodedInsn::VnmlaF32 { sd, sn, sm }
                }
            } else if is_fma_fms {
                // opc=0xA0, op6=0 → VFMA, op6=1 → VFMS.
                if op6 == 0 {
                    DecodedInsn::VfmaF32 { sd, sn, sm }
                } else {
                    DecodedInsn::VfmsF32 { sd, sn, sm }
                }
            } else if is_fnma_fnms {
                // opc=0x90, op6=0 → VFNMS, op6=1 → VFNMA. Same polarity flip
                // as VNMLA/VNMLS — cross-checked against arm-none-eabi-as.
                if op6 == 0 {
                    DecodedInsn::VfnmsF32 { sd, sn, sm }
                } else {
                    DecodedInsn::VfnmaF32 { sd, sn, sm }
                }
            } else {
                // is_three_reg_arith is the OR of all is_* members above; a
                // future opc added to that gate without a matching arm would
                // otherwise silently mis-decode as one of the existing
                // variants. Fail loudly so the maintainer extends dispatch.
                unreachable!(
                    "is_three_reg_arith member with no dispatch arm: opc={opc:#06x} op6={op6}"
                )
            });
        }

        // VMOV (immediate): {23,21,20}=111, op6=0. Loads an 8-bit VFP modified
        // immediate (abcdefgh) into Sd. op6=1 with the same opcode select is
        // the two-register "other" group (VABS/VNEG/VMOV-reg/VSQRT/VCMP/VCVT),
        // all decoded just below.
        if opc == 0x00B0 && op6 == 0 {
            if double {
                return Some(DecodedInsn::Undefined { halfword: hw1 });
            }
            // hw2 bits 7 and 5 are fixed-zero in the VMOV (immediate)
            // encoding (`...101 sz (0)0(0)0 imm4L`). A set bit makes the word
            // UNDEFINED (ARM ARM), so it must trap rather than execute as a
            // register write.
            if (hw2 & 0x00A0) != 0 {
                return Some(DecodedInsn::Undefined { halfword: hw1 });
            }
            let d = ((hw1 >> 6) & 1) as u8;
            let vd = ((hw2 >> 12) & 0xF) as u8;
            let sd = (vd << 1) | d;
            let imm4h = (hw1 & 0xF) as u32;
            let imm4l = (hw2 & 0xF) as u32;
            let imm8 = ((imm4h << 4) | imm4l) as u8;
            return Some(DecodedInsn::VmovImmF32 {
                sd,
                imm32: vfp_expand_imm32(imm8),
            });
        }

        // Two-register "other" group: {23,21,20}=111 (opc==0x00B0), op6=1.
        // The operation within the group is selected by opc2 = hw1[3:0]
        // (full-word bits[19:16]):
        //   opc2 == 0000 → VMOV-reg (op=0) / VABS  (op=1)
        //   opc2 == 0001 → VNEG     (op=0) / VSQRT (op=1)
        //   opc2 == 0100 → VCMP register / 0101 → VCMP #0.0 (E = hw2[7])
        //   opc2 ∈ {1000 int→float, 1100/1101 float→int} → VCVT
        // where op = hw2[7]. The remaining members (VCVTR, VCVTB/VCVTT,
        // VRINTR/Z/X, the fixed-point VCVT forms and the reserved rows such
        // as the F64↔F32 VCVT at opc2=0111) go to `fp::decode_other_2reg`.
        if opc == 0x00B0 && op6 == 1 {
            let opc2 = hw1 & 0xF;
            if opc2 == 0b0100 || opc2 == 0b0101 {
                if double {
                    return Some(DecodedInsn::Undefined { halfword: hw1 });
                }
                let with_zero = opc2 == 0b0101;
                let signaling = (hw2 >> 7) & 1 == 1;
                let d = ((hw1 >> 6) & 1) as u8;
                let vd = ((hw2 >> 12) & 0xF) as u8;
                let sd = (vd << 1) | d;
                let m = ((hw2 >> 5) & 1) as u8;
                let vm = (hw2 & 0xF) as u8;
                // VCMP #0.0: M:Vm are SBZ. A nonzero source field is a
                // malformed encoding (UNPREDICTABLE); reject it as Undefined
                // rather than silently comparing against zero — consistent
                // with the other VFP fixed-field checks (e.g. VMOV-imm). Real
                // compilers always emit Vm=0/M=0, so this rejects only
                // hand-crafted/garbage encodings.
                if with_zero && (m != 0 || vm != 0) {
                    return Some(DecodedInsn::Undefined { halfword: hw1 });
                }
                let sm = if with_zero { 0 } else { (vm << 1) | m };
                return Some(DecodedInsn::VcmpF32 {
                    sd,
                    sm,
                    with_zero,
                    signaling,
                });
            }
            // Two-register copy / unary group:
            //   opc2 == 0000 → VMOV-reg (op=0) / VABS (op=1)
            //   opc2 == 0001 → VNEG    (op=0) / VSQRT (op=1)
            // where op = hw2[7]. All four share the Sd/Sm split-bit layout
            // (D=hw1[6], Vd=hw2[15:12], M=hw2[5], Vm=hw2[3:0]); Sn is unused.
            // CP11 (double) is UNDEFINED on FPv5-SP, matching the other VFP ops.
            if opc2 == 0b0000 || opc2 == 0b0001 {
                if double {
                    return Some(DecodedInsn::Undefined { halfword: hw1 });
                }
                let op = (hw2 >> 7) & 1;
                let d = ((hw1 >> 6) & 1) as u8;
                let vd = ((hw2 >> 12) & 0xF) as u8;
                let sd = (vd << 1) | d;
                let m = ((hw2 >> 5) & 1) as u8;
                let vm = (hw2 & 0xF) as u8;
                let sm = (vm << 1) | m;
                return Some(if opc2 == 0b0000 {
                    if op == 0 {
                        DecodedInsn::VmovRegF32 { sd, sm }
                    } else {
                        DecodedInsn::VabsF32 { sd, sm }
                    }
                } else if op == 0 {
                    DecodedInsn::VnegF32 { sd, sm }
                } else {
                    DecodedInsn::VsqrtF32 { sd, sm }
                });
            }
            // VCVT between floating-point and integer.
            //   opc2 == 1000        → integer → float (VCVT.F32.<S32|U32>);
            //                         op (hw2[7]) selects signed (1) / unsigned
            //                         (0) source. Both halves are real VCVTs.
            //   opc2 == 1100 / 1101 → float → integer (VCVT.<U32|S32>.F32);
            //                         opc2[0] selects signed (1101) / unsigned
            //                         (1100). op (hw2[7]) selects round-toward-
            //                         zero (1, VCVT) vs FPSCR RMode (0, VCVTR).
            //                         The RTZ form is `VcvtF32ToInt`; VCVTR
            //                         goes to `fp::decode_other_2reg`
            //                         (`VcvtF32ToIntRm`).
            // CP11 (double) is UNDEFINED on FPv5-SP, matching the other VFP ops.
            if opc2 == 0b1000 || opc2 == 0b1100 || opc2 == 0b1101 {
                let op = (hw2 >> 7) & 1;
                let d = ((hw1 >> 6) & 1) as u8;
                let vd = ((hw2 >> 12) & 0xF) as u8;
                let sd = (vd << 1) | d;
                let m = ((hw2 >> 5) & 1) as u8;
                let vm = (hw2 & 0xF) as u8;
                let sm = (vm << 1) | m;
                if opc2 == 0b1000 {
                    // integer → float
                    if double {
                        return Some(DecodedInsn::Undefined { halfword: hw1 });
                    }
                    return Some(DecodedInsn::VcvtIntToF32 {
                        sd,
                        sm,
                        signed: op == 1,
                    });
                }
                // float → integer (opc2 1100/1101). CP11 (double) is
                // UNDEFINED for BOTH the RTZ (VCVT, op==1) and FPSCR-rounded
                // (VCVTR, op==0) forms, so check it before the op split — a
                // double VCVTR must trap as Undefined like every other CP11
                // VFP shape.
                if double {
                    return Some(DecodedInsn::Undefined { halfword: hw1 });
                }
                // RTZ (op==1, VCVT) is decoded here; VCVTR below.
                if op == 1 {
                    return Some(DecodedInsn::VcvtF32ToInt {
                        sd,
                        sm,
                        signed: opc2 == 0b1101,
                    });
                }
                // op == 0 → VCVTR (single, FPSCR-rounded): fp.rs below.
            }
            // VCVTR, VCVTB/VCVTT, VRINTR/Z/X, fixed-point VCVT and the
            // reserved members of the group.
            return Some(super::fp::decode_other_2reg(hw1, hw2));
        }

        // Only {23,21,20} = 100 with op6 = 1 is left: UNDEFINED.
        return None;
    }

    // hw1[11:8] = 1111 (0xEF prefix): Advanced SIMD space, absent on
    // ARMv8-M FP → UNDEFINED.
    None
}

/// Lossless decode of the coprocessor register-transfer / data-processing
/// rows (ARMv8-M ARM "Coprocessor instructions", T32 `111x 11xx` space):
///
/// | op1 = `hw1[9:4]` | `hw2[4]` | instruction          |
/// |----------------|--------|----------------------|
/// | `00010L`       | x      | MCRR (L=0) / MRRC (L=1) |
/// | `10xxxL`       | 1      | MCR (L=0) / MRC (L=1) |
/// | `10xxxx`       | 0      | CDP                  |
///
/// `hw1[12]` selects the `2` variant (0xFx prefix). Returns `None` for the
/// remaining rows (LDC/STC `0xxxxx`, reserved `00000x`, `11xxxx`), which
/// the caller keeps on [`decode_coproc_stub`]. Field layout:
///
/// * MCR/MRC: `hw1 = 111T 1110 opc1:3 L CRn`, `hw2 = Rt coproc opc2:3 1 CRm`
/// * MCRR/MRRC: `hw1 = 111T 1100 010L Rt2`, `hw2 = Rt coproc opc1:4 CRm`
/// * CDP: `hw1 = 111T 1110 opc1:4 CRn`, `hw2 = CRd coproc opc2:3 0 CRm`
///
/// The decoder is permissive about UNPREDICTABLE register choices (Rt/Rt2
/// = SP/PC, MRRC Rt == Rt2); the executor handles `Rt == 15` for MRC
/// (APSR_nzcv) and never writes PC from a coprocessor transfer.
fn decode_coproc_insn(hw1: u16, hw2: u16) -> Option<DecodedInsn> {
    let two = (hw1 & 0x1000) != 0;
    let coproc = ((hw2 >> 8) & 0xF) as u8;
    let op1 = (hw1 >> 4) & 0x3F;
    let l_bit = (op1 & 1) != 0;
    let rt = ((hw2 >> 12) & 0xF) as u8;
    let crm = (hw2 & 0xF) as u8;

    if (op1 & 0b11_1110) == 0b00_0100 {
        let rt2 = (hw1 & 0xF) as u8;
        let opc1 = ((hw2 >> 4) & 0xF) as u8;
        return Some(if l_bit {
            DecodedInsn::Mrrc {
                two,
                coproc,
                opc1,
                rt,
                rt2,
                crm,
            }
        } else {
            DecodedInsn::Mcrr {
                two,
                coproc,
                opc1,
                rt,
                rt2,
                crm,
            }
        });
    }

    if (op1 & 0b11_0000) == 0b10_0000 {
        let crn = (hw1 & 0xF) as u8;
        let opc2 = ((hw2 >> 5) & 0x7) as u8;
        if (hw2 & 0x0010) == 0 {
            return Some(DecodedInsn::Cdp {
                two,
                coproc,
                opc1: (op1 & 0xF) as u8,
                crd: rt,
                crn,
                crm,
                opc2,
            });
        }
        let opc1 = ((op1 >> 1) & 0x7) as u8;
        return Some(if l_bit {
            DecodedInsn::Mrc {
                two,
                coproc,
                opc1,
                crn,
                rt,
                opc2,
                crm,
            }
        } else {
            DecodedInsn::Mcr {
                two,
                coproc,
                opc1,
                crn,
                rt,
                opc2,
                crm,
            }
        });
    }

    None
}

/// Decode the writeback shape of a residual coprocessor-space instruction
/// (see [`DecodedInsn::CoprocStub`] for what still lands here).
///
/// Only the ARM-side destination register fields are extracted; the
/// coprocessor number, opcodes and immediate fields are intentionally
/// discarded — every stubbed access is executed as a silent no-op.
///
/// The classification covers three sub-encodings:
/// * **MCRR / MRRC** shape (`hw1 = 111x 1100 010L Rt2`, i.e. op1 =
///   `00010L`): `MRRC` (e.g. the CP11 64-bit `VMOV Rt,Rt2,Dm`) writes
///   both `Rt = hw2[15:12]` and `Rt2 = hw1[3:0]`. `MCRR` writes nothing.
///   (Before Phase R-4 coproc Step 0 the P bit `hw1[8]` was not checked, so
///   the `P=1 U=0 D=1 W=0` LDC/STC rows were misread as MRRC and zeroed
///   two unrelated registers.)
/// * **MCR / MRC / CDP / VMSR / VMRS** (top byte 0xEE / 0xFE,
///   `hw2[4] = 1` for MCR/MRC, `0` for CDP/data-proc): `MRC`-family
///   (L bit = `hw1[4]` set) writes `Rt = hw2[15:12]`. CDP and `MCR`
///   write nothing.
/// * **LDC / STC / other** (everything else): no ARM register is written.
///   Real `LDC` with writeback (`W=1`) would update `Rn`; the stub
///   intentionally does not, on the grounds that any firmware reaching
///   this point is already running outside its supported configuration.
fn decode_coproc_stub(hw1: u16, hw2: u16) -> DecodedInsn {
    let top = (hw1 >> 8) as u8;
    // op1 = hw1[9:4] == 00010L (hw1[9:5] == 00010).
    let is_double_xfer = (hw1 & 0x03E0) == 0x0040;
    let is_mcr_mrc_byte = matches!(top, 0xEE | 0xFE);

    if is_double_xfer {
        let l_bit = (hw1 >> 4) & 1;
        if l_bit == 1 {
            // MRRC / VMOV Rt,Rt2,Dm: writes Rt and Rt2.
            let rt = ((hw2 >> 12) & 0xF) as u8;
            let rt2 = (hw1 & 0xF) as u8;
            return DecodedInsn::CoprocStub {
                rt: Some(rt),
                rt2: Some(rt2),
            };
        }
        // MCRR / VMOV Dm,Rt,Rt2: side-effect only.
        return DecodedInsn::CoprocStub {
            rt: None,
            rt2: None,
        };
    }

    if is_mcr_mrc_byte && (hw2 & 0x0010) != 0 {
        // MCR (L=0) or MRC (L=1). L bit lives at hw1[4]. VMRS Rt,FPSCR
        // shares the MRC encoding shape, so it lands here too.
        let l_bit = (hw1 >> 4) & 1;
        if l_bit == 1 {
            let rt = ((hw2 >> 12) & 0xF) as u8;
            return DecodedInsn::CoprocStub {
                rt: Some(rt),
                rt2: None,
            };
        }
        // MCR / VMSR: side-effect only.
        return DecodedInsn::CoprocStub {
            rt: None,
            rt2: None,
        };
    }

    // CDP, CDP2, LDC/STC, Advanced SIMD data processing, VFP data
    // processing, VFP single-register transfers (`VMOV Sn,Rt` uses the
    // MCR-shape above; pure-FP `VADD.F32` etc. lands here): no ARM
    // register is written.
    DecodedInsn::CoprocStub {
        rt: None,
        rt2: None,
    }
}

/// Decode Thumb-2 32-bit load/store single data item.
///
/// hw1 layout (bits `[15:9]` = 1111100):
///   bit 8: S (sign-extend load)
///   bit 7: U bit — 1 = T3 (imm12 unsigned), 0 = T4/T2 (imm8+PUW or register)
///   bits `[6:5]`: size (00 byte, 01 halfword, 10 word)
///   bit 4: L (1 load, 0 store)
///   bits `[3:0]`: Rn
///
/// hw2 layout for T3 (imm12): Rt : imm12 (16 bits)
/// hw2 layout for T4 (imm8+PUW): Rt : 1 : P : U : W : imm8
/// hw2 layout for T2 (register): Rt : 000000 : imm2 : Rm
fn decode_load_store_single(hw1: u16, hw2: u16) -> DecodedInsn {
    let s_bit = (hw1 >> 8) & 1;
    let u_bit = (hw1 >> 7) & 1; // 1 = T3, 0 = T4/T2
    let size = (hw1 >> 5) & 0x03;
    let l_bit = (hw1 >> 4) & 1;
    let rn = (hw1 & 0x0F) as u8;
    let rt = ((hw2 >> 12) & 0x0F) as u8;

    // Rt=15 with a byte-sized LOAD is the preload hint family (PLD / PLI) —
    // the encoding re-purposes the load-byte / load-signed-byte space as a
    // hint by setting Rt to PC. C2.3.7 assigns the halfword hints only
    // to literal, positive offset, negative offset and register forms.
    if rt == 15 && l_bit == 1 {
        let hint_form = rn == 15 || u_bit == 1 || hw2 & 0x0f00 == 0x0c00 || hw2 & 0x0fc0 == 0;
        if size == 0 || (size == 1 && hint_form) {
            return DecodedInsn::PreloadHint;
        }
    }

    // Rt=15 is only valid for a word load (LDR.W PC, ... = LoadWritePC, an
    // interworking branch; the executor handles `op == Ldr && rt == 15`),
    // except LDRT (T4 with P:U:W = 110), where t == 15 is UNPREDICTABLE.
    // Stores with Rt=15 are UNPREDICTABLE.
    let word_load = s_bit == 0 && size == 0b10 && l_bit == 1;
    let ldrt = rn != 15 && u_bit == 0 && (hw2 & 0x0F00) == 0x0E00;
    if rt == 15 && (!word_load || ldrt) {
        return DecodedInsn::Undefined { halfword: hw1 };
    }

    // Rn=15 is the PC-relative literal form (LDR literal T2). It only applies
    // to loads — with Rn=PC and L=0 (store) the encoding is reserved.
    // bit 7 of hw1 is the U (add/subtract) bit for the literal form, and the
    // hw2 layout is always Rt:imm12 (no PUW, no register form).
    if rn == 15 {
        if l_bit == 0 {
            return DecodedInsn::Undefined { halfword: hw1 };
        }
        let op = match (s_bit, size) {
            (0, 0b10) => LoadStoreOp::Ldr,
            (0, 0b00) => LoadStoreOp::Ldrb,
            (0, 0b01) => LoadStoreOp::Ldrh,
            (1, 0b00) => LoadStoreOp::Ldrsb,
            (1, 0b01) => LoadStoreOp::Ldrsh,
            _ => return DecodedInsn::Undefined { halfword: hw1 },
        };
        let imm12 = (hw2 & 0x0FFF) as i32;
        let imm = if u_bit == 1 { imm12 } else { -imm12 };
        return DecodedInsn::LoadStoreLiteral { op, rt, imm };
    }

    // Map (S, size, L) to LoadStoreOp. Only valid combinations are accepted.
    let op = match (s_bit, size, l_bit) {
        (0, 0b10, 1) => LoadStoreOp::Ldr,
        (0, 0b10, 0) => LoadStoreOp::Str,
        (0, 0b00, 1) => LoadStoreOp::Ldrb,
        (0, 0b00, 0) => LoadStoreOp::Strb,
        (0, 0b01, 1) => LoadStoreOp::Ldrh,
        (0, 0b01, 0) => LoadStoreOp::Strh,
        (1, 0b00, 1) => LoadStoreOp::Ldrsb,
        (1, 0b01, 1) => LoadStoreOp::Ldrsh,
        _ => return DecodedInsn::Undefined { halfword: hw1 },
    };

    if u_bit == 1 {
        // T3: imm12 unsigned, offset addressing, no writeback
        let imm12 = (hw2 & 0x0FFF) as i32;
        DecodedInsn::LoadStoreImm {
            op,
            rt,
            rn,
            imm: imm12,
            index: true,
            wback: false,
            unpriv: false,
        }
    } else if (hw2 & 0x0800) != 0 {
        // T4: imm8 with P/U/W
        let p = (hw2 >> 10) & 1;
        let u = (hw2 >> 9) & 1;
        let w = (hw2 >> 8) & 1;
        let imm8 = (hw2 & 0xFF) as i32;
        // Per ARMv8-M C2.4.38: U=1 adds, U=0 subtracts the 8-bit unsigned
        // magnitude. imm is stored as a signed byte offset for the executor.
        let signed_imm = if u == 1 { imm8 } else { -imm8 };

        // P=0, W=0 is reserved for PLI / unprivileged load/store forms.
        if p == 0 && w == 0 {
            return DecodedInsn::Undefined { halfword: hw1 };
        }

        // Writeback with rt == rn is UNPREDICTABLE per ARMv8-M. Reject at
        // decode time rather than letting the write order become an
        // implementation detail.
        if w == 1 && rt == rn {
            return DecodedInsn::Undefined { halfword: hw1 };
        }

        DecodedInsn::LoadStoreImm {
            op,
            rt,
            rn,
            imm: signed_imm,
            index: p == 1,
            wback: w == 1,
            // P:U:W = 110 is the LDRT / STRT family.
            unpriv: p == 1 && u == 1 && w == 0,
        }
    } else if (hw2 & 0x0FC0) == 0 {
        // T2: register offset with optional LSL imm2
        let shift = ((hw2 >> 4) & 0x03) as u8;
        let rm = (hw2 & 0x0F) as u8;
        DecodedInsn::LoadStoreReg {
            op,
            rt,
            rn,
            rm,
            shift,
        }
    } else {
        DecodedInsn::Undefined { halfword: hw1 }
    }
}

/// Map an op4 (bits `[8:5]` of hw1) + S bit + Rn + Rd to a `DataProcOp`,
/// applying the canonical Rn=15 / Rd=15+S re-encodings (MOV/MVN/TST/TEQ/
/// CMP/CMN). Returns `None` for reserved op4 values.
fn data_proc_op_from_op4(op4: u16, setflags: bool, rn: u8, rd: u8) -> Option<DataProcOp> {
    Some(match op4 {
        0b0000 => {
            if rd == 15 && setflags {
                DataProcOp::Tst
            } else {
                DataProcOp::And
            }
        }
        0b0001 => DataProcOp::Bic,
        0b0010 => {
            if rn == 15 {
                DataProcOp::Mov
            } else {
                DataProcOp::Orr
            }
        }
        0b0011 => {
            if rn == 15 {
                DataProcOp::Mvn
            } else {
                DataProcOp::Orn
            }
        }
        0b0100 => {
            if rd == 15 && setflags {
                DataProcOp::Teq
            } else {
                DataProcOp::Eor
            }
        }
        0b1000 => {
            if rd == 15 && setflags {
                DataProcOp::Cmn
            } else {
                DataProcOp::Add
            }
        }
        0b1010 => DataProcOp::Adc,
        0b1011 => DataProcOp::Sbc,
        0b1101 => {
            if rd == 15 && setflags {
                DataProcOp::Cmp
            } else {
                DataProcOp::Sub
            }
        }
        0b1110 => DataProcOp::Rsb,
        _ => return None,
    })
}

/// Decode Thumb-2 data processing (shifted register).
///
/// Encoding:
///   hw1 = 11101 01 op4 S Rn           (bits `[15:9]`=1110101, `[8:5]`=op, `[4]`=S, `[3:0]`=Rn)
///   hw2 = 0 imm3 Rd imm2 type Rm      (bit `[15]`=0, `[14:12]`=imm3, `[11:8]`=Rd,
///                                      `[7:6]`=imm2, `[5:4]`=type, `[3:0]`=Rm)
///   imm5 = imm3:imm2
fn decode_data_proc_shifted_reg(hw1: u16, hw2: u16) -> DecodedInsn {
    let op4 = (hw1 >> 5) & 0x0F;
    let s_bit = (hw1 >> 4) & 1;
    let rn = (hw1 & 0x0F) as u8;
    let imm3 = (hw2 >> 12) & 0x07;
    let rd = ((hw2 >> 8) & 0x0F) as u8;
    let imm2 = (hw2 >> 6) & 0x03;
    let type_bits = ((hw2 >> 4) & 0x03) as u8;
    let rm = (hw2 & 0x0F) as u8;
    let imm5 = ((imm3 << 2) | imm2) as u8;
    let setflags = s_bit != 0;

    let Some(op) = data_proc_op_from_op4(op4, setflags, rn, rd) else {
        return DecodedInsn::Undefined { halfword: hw1 };
    };

    let shift = ImmShift::decode(type_bits, imm5);

    DecodedInsn::DataProcReg {
        op,
        rd,
        rn,
        rm,
        shift,
        setflags,
    }
}

/// Decode Thumb-2 data processing (register): CLZ and RBIT.
///
/// Encoding (ARMv8-M ARM C2.4.18 / C2.4.118):
///   CLZ:  hw1 = 1111 1010 1011 Rm,  hw2 = 1111 Rd 1000 Rm
///   RBIT: hw1 = 1111 1010 1001 Rm,  hw2 = 1111 Rd 1010 Rm
/// Both repeat Rm in `hw1[3:0]` and `hw2[3:0]`.
fn decode_data_proc_reg_misc(hw1: u16, hw2: u16) -> DecodedInsn {
    let op1 = (hw1 >> 4) & 0x0F;
    let rm = (hw1 & 0x0F) as u8;
    let rd = ((hw2 >> 8) & 0x0F) as u8;
    let op2 = (hw2 >> 4) & 0x0F;

    match (op1, op2) {
        (0b1011, 0b1000) => DecodedInsn::Clz { rd, rm },
        (0b1001, 0b1010) => DecodedInsn::Rbit { rd, rm },
        _ => DecodedInsn::Undefined { halfword: hw1 },
    }
}

/// Decode Thumb-2 data processing (modified immediate).
///
/// Encoding:
///   hw1 = 11110 i 0 op4 S Rn         (bits `[15:11]`=11110, `[9]`=0, `[8:5]`=op, `[4]`=S, `[3:0]`=Rn)
///   hw2 = 0 imm3 Rd imm8              (bits `[15]`=0, `[14:12]`=imm3, `[11:8]`=Rd, `[7:0]`=imm8)
///   imm12 = i : imm3 : imm8
fn decode_data_proc_modified_imm(hw1: u16, hw2: u16) -> DecodedInsn {
    let op4 = (hw1 >> 5) & 0x0F;
    let s_bit = (hw1 >> 4) & 1;
    let rn = (hw1 & 0x0F) as u8;
    let i_bit = (hw1 >> 10) & 1;
    let imm3 = (hw2 >> 12) & 0x07;
    let rd = ((hw2 >> 8) & 0x0F) as u8;
    let imm8 = hw2 & 0xFF;
    let imm12 = (i_bit << 11) | (imm3 << 8) | imm8;

    let setflags = s_bit != 0;

    let Some(op) = data_proc_op_from_op4(op4, setflags, rn, rd) else {
        return DecodedInsn::Undefined { halfword: hw1 };
    };

    DecodedInsn::DataProcImm {
        op,
        rd,
        rn,
        imm12,
        setflags,
    }
}

/// Decode Thumb-2 data processing (plain binary immediate).
///
/// Encoding:
///   hw1 = 11110 i 1 op5 Rn
///   hw2 =  0 imm3 Rd imm8
fn decode_data_proc_plain_imm(hw1: u16, hw2: u16) -> DecodedInsn {
    let op5 = (hw1 >> 4) & 0x1F;
    let rn = (hw1 & 0x0F) as u8;
    let i_bit = (hw1 >> 10) & 1;
    let imm3 = (hw2 >> 12) & 0x07;
    let rd = ((hw2 >> 8) & 0x0F) as u8;
    let imm8 = hw2 & 0xFF;
    let imm12 = (i_bit << 11) | (imm3 << 8) | imm8;

    match op5 {
        0b00000 => {
            // ADDW (ADR if Rn==15 — same variant, executor reads PC for Rn=15)
            DecodedInsn::AddwImm { rd, rn, imm12 }
        }
        0b01010 => {
            // SUBW (also ADR form when Rn==15)
            DecodedInsn::SubwImm { rd, rn, imm12 }
        }
        0b00100 => {
            // MOVW: imm16 = imm4 (Rn field) : i : imm3 : imm8
            let imm4 = rn as u16;
            let imm16 = (imm4 << 12) | imm12;
            DecodedInsn::MovwImm16 { rd, imm16 }
        }
        0b01100 => {
            // MOVT
            let imm4 = rn as u16;
            let imm16 = (imm4 << 12) | imm12;
            DecodedInsn::MovtImm16 { rd, imm16 }
        }
        0b10100 => {
            // SBFX Rd, Rn, #lsb, #width
            let lsb = (imm3 << 2 | ((hw2 >> 6) & 0x03)) as u8;
            let widthm1 = (hw2 & 0x1F) as u8;
            DecodedInsn::Sbfx {
                rd,
                rn,
                lsb,
                width: widthm1 + 1,
            }
        }
        0b10110 => {
            // BFI / BFC (BFC when Rn=15)
            let lsb = (imm3 << 2 | ((hw2 >> 6) & 0x03)) as u8;
            let msb = (hw2 & 0x1F) as u8;
            // Per ARMv8-M, msb < lsb is UNPREDICTABLE; reject at decode time
            // to avoid a shift overflow in the executor on malformed encodings.
            if msb < lsb {
                return DecodedInsn::Undefined { halfword: hw1 };
            }
            let width = msb - lsb + 1;
            if rn == 15 {
                DecodedInsn::Bfc { rd, lsb, width }
            } else {
                DecodedInsn::Bfi { rd, rn, lsb, width }
            }
        }
        0b10000 | 0b10010 | 0b11000 | 0b11010 => decode_int::decode_sat(hw1, hw2),
        0b11100 => {
            // UBFX Rd, Rn, #lsb, #width
            let lsb = (imm3 << 2 | ((hw2 >> 6) & 0x03)) as u8;
            let widthm1 = (hw2 & 0x1F) as u8;
            DecodedInsn::Ubfx {
                rd,
                rn,
                lsb,
                width: widthm1 + 1,
            }
        }
        _ => DecodedInsn::Undefined { halfword: hw1 },
    }
}

/// Decode a 16-bit Thumb instruction. Always succeeds (unknown → Undefined).
fn decode_16bit(hw: u16) -> DecodedInsn {
    // Dispatch on bits [15:12] for misc group, then fall back to coarser groups.
    if hw >> 12 == 0b1011 {
        return decode_misc_16bit(hw);
    }

    // Top 6 bits are used for finer dispatch in the load/store groups.
    let top6 = hw >> 10;
    match top6 {
        // 01 0010..01 0011: LDR literal (PC-relative)
        0b01_0010 | 0b01_0011 => {
            let rt = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            DecodedInsn::LdrLiteral { rt, imm8 }
        }
        // 01 0100..01 0111: Load/store register offset (8 ops)
        0b01_0100..=0b01_0111 => decode_load_store_reg(hw),
        // 01 1000..01 1011: STR/LDR imm5 (word)
        0b01_1000..=0b01_1011 => decode_ls_imm5(hw, false),
        // 01 1100..01 1111: STRB/LDRB imm5
        0b01_1100..=0b01_1111 => decode_ls_imm5(hw, true),
        // 10 0000..10 0011: STRH/LDRH imm5
        0b10_0000..=0b10_0011 => decode_ls_imm5_half(hw),
        // 10 0100..10 0111: STR/LDR (SP-relative)
        0b10_0100..=0b10_0111 => {
            let is_load = (hw >> 11) & 1 != 0;
            let rt = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            if is_load {
                DecodedInsn::LdrSpImm { rt, imm8 }
            } else {
                DecodedInsn::StrSpImm { rt, imm8 }
            }
        }
        // 10 1000..10 1001: ADR
        0b10_1000 | 0b10_1001 => {
            let rd = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            DecodedInsn::Adr { rd, imm8 }
        }
        // 10 1010..10 1011: ADD Rd, SP, #imm8
        0b10_1010 | 0b10_1011 => {
            let rd = ((hw >> 8) & 0x07) as u8;
            let imm8 = (hw & 0xFF) as u8;
            DecodedInsn::AddSpImm { rd, imm8 }
        }
        // 11 0000..11 0001: STMIA Rn!
        0b11_0000 | 0b11_0001 => {
            let rn = ((hw >> 8) & 0x07) as u8;
            let register_list = (hw & 0xFF) as u8;
            DecodedInsn::Stm { rn, register_list }
        }
        // 11 0010..11 0011: LDMIA Rn!
        0b11_0010 | 0b11_0011 => {
            let rn = ((hw >> 8) & 0x07) as u8;
            let register_list = (hw & 0xFF) as u8;
            DecodedInsn::Ldm { rn, register_list }
        }
        // 11 0100..11 0111: Conditional branch / SVC
        0b11_0100..=0b11_0111 => {
            let cond = ((hw >> 8) & 0x0F) as u8;
            let imm8 = (hw & 0xFF) as u8;
            match cond {
                0b1110 => DecodedInsn::Undefined { halfword: hw }, // permanently undefined
                0b1111 => DecodedInsn::Svc { imm8 },
                _ => {
                    let offset = sign_extend(imm8 as u32, 8) << 1;
                    DecodedInsn::BranchCond { cond, imm8: offset }
                }
            }
        }
        // 11 1000..11 1001: Unconditional branch
        0b11_1000 | 0b11_1001 => {
            let imm11 = (hw & 0x7FF) as u32;
            let offset = sign_extend(imm11, 11) << 1;
            DecodedInsn::BranchUncond { imm11: offset }
        }
        _ => {
            let op = hw >> 13; // bits [15:13]
            match op {
                0b000 => decode_shift_add_sub(hw),
                0b001 => decode_mov_cmp_add_sub_imm8(hw),
                0b010 => decode_data_special_branch(hw),
                _ => DecodedInsn::Undefined { halfword: hw },
            }
        }
    }
}

/// Load/store register offset (bits `[15:10]` = 010 1xx).
/// Encoding: `0101 ooom mmnn nttt` where opcode is bits `[11:9]`.
fn decode_load_store_reg(hw: u16) -> DecodedInsn {
    let opcode = (hw >> 9) & 0x07;
    let rm = ((hw >> 6) & 0x07) as u8;
    let rn = ((hw >> 3) & 0x07) as u8;
    let rt = (hw & 0x07) as u8;
    match opcode {
        0b000 => DecodedInsn::StrReg { rt, rn, rm },
        0b001 => DecodedInsn::StrhReg { rt, rn, rm },
        0b010 => DecodedInsn::StrbReg { rt, rn, rm },
        0b011 => DecodedInsn::LdrsbReg { rt, rn, rm },
        0b100 => DecodedInsn::LdrReg { rt, rn, rm },
        0b101 => DecodedInsn::LdrhReg { rt, rn, rm },
        0b110 => DecodedInsn::LdrbReg { rt, rn, rm },
        0b111 => DecodedInsn::LdrshReg { rt, rn, rm },
        _ => unreachable!(),
    }
}

/// Decode STR/LDR imm5 (word) or STRB/LDRB imm5 depending on `byte`.
fn decode_ls_imm5(hw: u16, byte: bool) -> DecodedInsn {
    let is_load = (hw >> 11) & 1 != 0;
    let imm5 = ((hw >> 6) & 0x1F) as u8;
    let rn = ((hw >> 3) & 0x07) as u8;
    let rt = (hw & 0x07) as u8;
    match (byte, is_load) {
        (false, false) => DecodedInsn::StrImm { rt, rn, imm5 },
        (false, true) => DecodedInsn::LdrImm { rt, rn, imm5 },
        (true, false) => DecodedInsn::StrbImm { rt, rn, imm5 },
        (true, true) => DecodedInsn::LdrbImm { rt, rn, imm5 },
    }
}

/// Decode STRH/LDRH imm5 (halfword).
fn decode_ls_imm5_half(hw: u16) -> DecodedInsn {
    let is_load = (hw >> 11) & 1 != 0;
    let imm5 = ((hw >> 6) & 0x1F) as u8;
    let rn = ((hw >> 3) & 0x07) as u8;
    let rt = (hw & 0x07) as u8;
    if is_load {
        DecodedInsn::LdrhImm { rt, rn, imm5 }
    } else {
        DecodedInsn::StrhImm { rt, rn, imm5 }
    }
}

/// Bits `[15:13]` = 000: Shift (imm), Add, Sub
fn decode_shift_add_sub(hw: u16) -> DecodedInsn {
    let op = (hw >> 11) & 0x03; // bits [12:11]
    let rd = (hw & 0x07) as u8;
    let rm_or_rn = ((hw >> 3) & 0x07) as u8;
    let imm5 = ((hw >> 6) & 0x1F) as u8;

    match op {
        0b00 => DecodedInsn::LslImm {
            rd,
            rm: rm_or_rn,
            imm5,
        },
        0b01 => DecodedInsn::LsrImm {
            rd,
            rm: rm_or_rn,
            imm5,
        },
        0b10 => DecodedInsn::AsrImm {
            rd,
            rm: rm_or_rn,
            imm5,
        },
        0b11 => {
            // Add/subtract
            let op2 = (hw >> 9) & 0x03; // bits [10:9]
            let rn = rm_or_rn;
            match op2 {
                0b00 => {
                    let rm = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::AddReg3 { rd, rn, rm }
                }
                0b01 => {
                    let rm = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::SubReg3 { rd, rn, rm }
                }
                0b10 => {
                    let imm3 = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::AddImm3 { rd, rn, imm3 }
                }
                0b11 => {
                    let imm3 = ((hw >> 6) & 0x07) as u8;
                    DecodedInsn::SubImm3 { rd, rn, imm3 }
                }
                _ => unreachable!(),
            }
        }
        _ => unreachable!(),
    }
}

/// Bits `[15:13]` = 001: MOV/CMP/ADD/SUB imm8
fn decode_mov_cmp_add_sub_imm8(hw: u16) -> DecodedInsn {
    let op = (hw >> 11) & 0x03; // bits [12:11]
    let rd = ((hw >> 8) & 0x07) as u8; // bits [10:8]
    let imm8 = (hw & 0xFF) as u8;

    match op {
        0b00 => DecodedInsn::MovsImm8 { rd, imm8 },
        0b01 => DecodedInsn::CmpImm8 { rn: rd, imm8 },
        0b10 => DecodedInsn::AddImm8 { rdn: rd, imm8 },
        0b11 => DecodedInsn::SubImm8 { rdn: rd, imm8 },
        _ => unreachable!(),
    }
}

/// Bits `[15:13]` = 010: Data processing, special data, branch
fn decode_data_special_branch(hw: u16) -> DecodedInsn {
    let top6 = hw >> 10; // bits [15:10]

    match top6 {
        0b010000 => decode_data_processing_reg(hw),
        0b010001 => decode_special_data_branch(hw),
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

/// Bits `[15:10]` = 010000: Data processing (register).
///
/// Field layout: `[9:6]` = opcode, `[5:3]` = Rm/Rs, `[2:0]` = Rdn/Rn/Rd
fn decode_data_processing_reg(hw: u16) -> DecodedInsn {
    let opcode = (hw >> 6) & 0x0F; // bits [9:6]
    let rdn = (hw & 0x07) as u8; // bits [2:0]
    let rm = ((hw >> 3) & 0x07) as u8; // bits [5:3]

    match opcode {
        0b0000 => DecodedInsn::AndReg { rdn, rm },
        0b0001 => DecodedInsn::EorReg { rdn, rm },
        0b0010 => DecodedInsn::LslReg { rdn, rs: rm },
        0b0011 => DecodedInsn::LsrReg { rdn, rs: rm },
        0b0100 => DecodedInsn::AsrReg { rdn, rs: rm },
        0b0101 => DecodedInsn::AdcReg { rdn, rm },
        0b0110 => DecodedInsn::SbcReg { rdn, rm },
        0b0111 => DecodedInsn::RorReg { rdn, rs: rm },
        0b1000 => DecodedInsn::TstReg { rn: rdn, rm },
        0b1001 => DecodedInsn::RsbImm { rd: rdn, rn: rm },
        0b1010 => DecodedInsn::CmpReg { rn: rdn, rm },
        0b1011 => DecodedInsn::CmnReg { rn: rdn, rm },
        0b1100 => DecodedInsn::OrrReg { rdn, rm },
        0b1101 => DecodedInsn::MulReg { rdn, rn: rm },
        0b1110 => DecodedInsn::BicReg { rdn, rm },
        0b1111 => DecodedInsn::MvnReg { rd: rdn, rm },
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

/// Bits `[15:12]` = 1011: Miscellaneous 16-bit instructions.
///
/// Handles SP adjust, PUSH/POP, extend, byte-reverse. CBZ/CBNZ, IT,
/// and hints are deferred to later steps.
fn decode_misc_16bit(hw: u16) -> DecodedInsn {
    // CBZ / CBNZ: bits [15:12] = 1011, bit 10 = 0, bit 8 = 1
    //   bit 11 = op (0 = CBZ, 1 = CBNZ)
    //   bit 9  = i (high bit of 6-bit unsigned offset)
    //   bits [7:3] = imm5 (low 5 bits of offset)
    //   bits [2:0] = Rn (R0-R7)
    //   Target = architectural_pc + ZeroExtend(i:imm5:0, 7)
    if (hw & 0x0500) == 0x0100 && (hw >> 12) == 0b1011 {
        let op = (hw >> 11) & 1;
        let i = (hw >> 9) & 1;
        let imm5 = (hw >> 3) & 0x1F;
        let rn = (hw & 0x07) as u8;
        let offset = ((i << 6) | (imm5 << 1)) as i32;
        return if op == 0 {
            DecodedInsn::Cbz { rn, offset }
        } else {
            DecodedInsn::Cbnz { rn, offset }
        };
    }

    // ADD/SUB SP, #imm7: top byte [15:8] = 10110000, S (sub) bit at [7]
    if hw >> 8 == 0b1011_0000 {
        let imm7 = (hw & 0x7F) as u8;
        if hw & (1 << 7) == 0 {
            return DecodedInsn::AddSpSp { imm7 };
        } else {
            return DecodedInsn::SubSpSp { imm7 };
        }
    }

    // PUSH: bits [15:9] = 1011010
    if hw >> 9 == 0b101_1010 {
        let register_list = (hw & 0xFF) as u8;
        let lr = hw & (1 << 8) != 0;
        return DecodedInsn::Push { register_list, lr };
    }

    // POP: bits [15:9] = 1011110
    if hw >> 9 == 0b101_1110 {
        let register_list = (hw & 0xFF) as u8;
        let pc = hw & (1 << 8) != 0;
        return DecodedInsn::Pop { register_list, pc };
    }

    // Hints (NOP / YIELD / WFE / WFI / SEV) and IT: top byte = 10111111
    // Encoding: 1011_1111 cccc_mmmm
    //   mask=0000 → hint (low byte selects NOP/YIELD/WFE/WFI/SEV)
    //   mask!=0000 → IT block, firstcond=cccc, mask=mmmm
    if hw >> 8 == 0b1011_1111 {
        let low_nibble = (hw & 0x0F) as u8;
        let high_nibble = ((hw >> 4) & 0x0F) as u8;
        if low_nibble == 0 {
            return match high_nibble {
                0x0 => DecodedInsn::Nop,
                0x1 => DecodedInsn::Yield,
                0x2 => DecodedInsn::Wfe,
                0x3 => DecodedInsn::Wfi,
                0x4 => DecodedInsn::Sev,
                _ => DecodedInsn::Nop, // other hints treated as NOP
            };
        } else {
            return DecodedInsn::It {
                firstcond: high_nibble,
                mask: low_nibble,
            };
        }
    }

    // CPS (CPSIE / CPSID): bits [15:5] = 10110110011, bit[4] = IM,
    // bits [2:0] = A:I:F. RP2350 (ARMv8-M Mainline) implements the `i`,
    // `f`, and combined `if` variants. The `a` (AsyncFault) bit and any
    // mask containing it are still UNPREDICTABLE on RP2350 — we return
    // Undefined to surface the firmware bug rather than silently absorb.
    if hw >> 5 == 0b101_1011_0011 {
        let im = hw & (1 << 4) != 0;
        let flags = (hw & 0x07) as u8; // A:I:F
        // A bit (bit 2) is not implemented on RP2350.
        if flags & 0b100 != 0 || flags == 0 {
            return DecodedInsn::Undefined { halfword: hw };
        }
        return match (im, flags) {
            (false, 0b010) => DecodedInsn::Cpsie,
            (true, 0b010) => DecodedInsn::Cpsid,
            (false, 0b001) => DecodedInsn::CpsieF,
            (true, 0b001) => DecodedInsn::CpsidF,
            (false, 0b011) => DecodedInsn::CpsieIf,
            (true, 0b011) => DecodedInsn::CpsidIf,
            _ => DecodedInsn::Undefined { halfword: hw },
        };
    }

    // BKPT #imm8: top byte = 10111110
    if hw >> 8 == 0b1011_1110 {
        let imm8 = (hw & 0xFF) as u8;
        return DecodedInsn::Bkpt { imm8 };
    }

    // Extend / reverse: 10-bit signature at bits [15:6]
    let rd = (hw & 0x07) as u8;
    let rm = ((hw >> 3) & 0x07) as u8;
    let top10 = hw >> 6;
    match top10 {
        0b10_1100_1000 => DecodedInsn::Sxth { rd, rm },
        0b10_1100_1001 => DecodedInsn::Sxtb { rd, rm },
        0b10_1100_1010 => DecodedInsn::Uxth { rd, rm },
        0b10_1100_1011 => DecodedInsn::Uxtb { rd, rm },
        0b10_1110_1000 => DecodedInsn::Rev { rd, rm },
        0b10_1110_1001 => DecodedInsn::Rev16 { rd, rm },
        0b10_1110_1011 => DecodedInsn::Revsh { rd, rm },
        _ => DecodedInsn::Undefined { halfword: hw },
    }
}

/// Bits `[15:10]` = 010001: Special data instructions and branch
fn decode_special_data_branch(hw: u16) -> DecodedInsn {
    let op = (hw >> 8) & 0x03; // bits [9:8]
    // Low 3 bits of Rd (for ADD/MOV) or Rn (for CMP).
    let low3 = (hw & 0x07) as u8; // bits [2:0]
    let rm = ((hw >> 3) & 0x0F) as u8; // bits [6:3] (4-bit, includes high regs)
    // High bit of Rd (ADD/MOV) or Rn (CMP) — called D for ADD/MOV, N for CMP.
    let high_bit = ((hw >> 7) & 0x01) as u8;
    let rdn = (high_bit << 3) | low3;

    match op {
        0b00 => DecodedInsn::AddRegHigh { rd: rdn, rm },
        0b01 => DecodedInsn::CmpRegHigh { rn: rdn, rm },
        0b10 => DecodedInsn::MovRegHigh { rd: rdn, rm },
        0b11 => {
            if hw & 7 == 0b100 {
                return if hw & 0x80 != 0 {
                    DecodedInsn::Blxns { rm }
                } else {
                    DecodedInsn::Bxns { rm }
                };
            }
            // Bit 7 distinguishes BLX (1) from BX (0).
            if hw & 0x80 != 0 {
                DecodedInsn::Blx { rm }
            } else {
                DecodedInsn::Bx { rm }
            }
        }
        _ => unreachable!(),
    }
}

/// Sign-extend a value with `bits` significant bits to i32.
fn sign_extend(value: u32, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((value << shift) as i32) >> shift
}

/// ARMv8-M ThumbExpandImm with carry-out.
///
/// Expands a 12-bit Thumb-2 modified immediate into a 32-bit value. See
/// ARMv8-M ARM A5.3.2. The layout of `imm12` is `i:imm3:imm8` as assembled
/// by the decoder before calling this helper.
///
/// For `imm12[11:10] == 00`, a fixed 2-bit expansion pattern is used and
/// carry_out == carry_in.
/// Otherwise, a single-bit-set-followed-by-7-bits value is rotated right,
/// and carry_out is the new bit 31.
pub fn thumb_expand_imm_c(imm12: u32, carry_in: bool) -> (u32, bool) {
    debug_assert!(imm12 & !0xFFF == 0);
    let top2 = (imm12 >> 10) & 0x03;
    if top2 == 0 {
        let pattern = (imm12 >> 8) & 0x03;
        let byte = imm12 & 0xFF;
        let value = match pattern {
            0b00 => byte,
            0b01 => (byte << 16) | byte,
            0b10 => (byte << 24) | (byte << 8),
            0b11 => (byte << 24) | (byte << 16) | (byte << 8) | byte,
            _ => unreachable!(),
        };
        (value, carry_in)
    } else {
        // Rotation: unrotated = '1' : imm12[6:0] (8 bits with high bit set)
        let unrotated = 0x80 | (imm12 & 0x7F);
        let shift = (imm12 >> 7) & 0x1F;
        let result = unrotated.rotate_right(shift);
        let carry_out = result >> 31 != 0;
        (result, carry_out)
    }
}

/// Compute ThumbExpandImm without tracking the carry-out (convenience wrapper).
pub fn thumb_expand_imm(imm12: u32) -> u32 {
    thumb_expand_imm_c(imm12, false).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decoded_insn_size() {
        assert_eq!(std::mem::size_of::<DecodedInsn>(), 12);
    }

    #[test]
    fn data_proc_reg_resolves_every_immediate_shift_encoding() {
        for type_bits in 0..4u16 {
            for imm5 in 0..32u16 {
                let hw2 = ((imm5 >> 2) << 12) | ((imm5 & 3) << 6) | (type_bits << 4);
                let DecodedInsn::DataProcReg { shift, .. } =
                    decode_data_proc_shifted_reg(0xea00, hw2)
                else {
                    panic!("expected DataProcReg for type={type_bits} imm5={imm5}");
                };
                let (kind, amount) = decode_imm_shift(type_bits as u8, imm5 as u8);
                let expected = match (kind, amount) {
                    (ShiftType::Lsl, 0) => ImmShift::None,
                    (ShiftType::Lsl, n) => ImmShift::Lsl(n),
                    (ShiftType::Lsr, n) => ImmShift::Lsr(n),
                    (ShiftType::Asr, n) => ImmShift::Asr(n),
                    (ShiftType::Ror, n) => ImmShift::Ror(n),
                    (ShiftType::Rrx, _) => ImmShift::Rrx,
                };
                assert_eq!(shift, expected, "type={type_bits} imm5={imm5}");
            }
        }
    }

    #[test]
    fn decode_movs_r0_42() {
        let insn = decode(0x202A, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovsImm8 { rd: 0, imm8: 42 });
        assert_eq!(insn.width(), 2);
    }

    #[test]
    fn kind_matches_variant_for_representative_decodes() {
        // MOVS Rd, #imm8
        assert_eq!(decode(0x202A, None).unwrap().kind(), InsnKind::MovsImm8);
        // NOP (unit variant)
        assert_eq!(decode(0xBF00, None).unwrap().kind(), InsnKind::Nop);
        // Undefined sentinel
        assert_eq!(decode(0xDE00, None).unwrap().kind(), InsnKind::Undefined);
    }

    #[test]
    fn decode_movs_r7_255() {
        let insn = decode(0x27FF, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovsImm8 { rd: 7, imm8: 255 });
    }

    #[test]
    fn decode_adds_r0_r1_imm3_1() {
        // ADDS R0, R1, #1 = 0x1C48
        let insn = decode(0x1C48, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::AddImm3 {
                rd: 0,
                rn: 1,
                imm3: 1
            }
        );
    }

    #[test]
    fn decode_adds_r0_r1_r2() {
        // ADDS R0, R1, R2 = 0x1888
        let insn = decode(0x1888, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::AddReg3 {
                rd: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_subs_r0_r1_imm3_1() {
        // SUBS R0, R1, #1 = 0x1E48
        let insn = decode(0x1E48, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::SubImm3 {
                rd: 0,
                rn: 1,
                imm3: 1
            }
        );
    }

    #[test]
    fn decode_subs_r0_r1_r2() {
        // SUBS R0, R1, R2 = 0x1A88
        let insn = decode(0x1A88, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::SubReg3 {
                rd: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_adds_r0_imm8_100() {
        // ADDS R0, #100 = 0x3064
        let insn = decode(0x3064, None).unwrap();
        assert_eq!(insn, DecodedInsn::AddImm8 { rdn: 0, imm8: 100 });
    }

    #[test]
    fn decode_subs_r0_imm8_50() {
        // SUBS R0, #50 = 0x3832
        let insn = decode(0x3832, None).unwrap();
        assert_eq!(insn, DecodedInsn::SubImm8 { rdn: 0, imm8: 50 });
    }

    #[test]
    fn decode_cmp_r0_imm8_0() {
        // CMP R0, #0 = 0x2800
        let insn = decode(0x2800, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmpImm8 { rn: 0, imm8: 0 });
    }

    #[test]
    fn decode_cmp_r0_r1() {
        // CMP R0, R1 = 0x4288
        let insn = decode(0x4288, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmpReg { rn: 0, rm: 1 });
    }

    #[test]
    fn decode_cmn_r0_r1() {
        // CMN R0, R1 = 0x42C8
        let insn = decode(0x42C8, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmnReg { rn: 0, rm: 1 });
    }

    #[test]
    fn decode_mov_r0_r1() {
        // MOV R0, R1 = 0x4608
        let insn = decode(0x4608, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovRegHigh { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_mov_r8_r3() {
        // MOV R8, R3 = 0x4698
        let insn = decode(0x4698, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovRegHigh { rd: 8, rm: 3 });
    }

    #[test]
    fn decode_add_r0_r8() {
        // ADD R0, R8 = 0x4440
        let insn = decode(0x4440, None).unwrap();
        assert_eq!(insn, DecodedInsn::AddRegHigh { rd: 0, rm: 8 });
    }

    #[test]
    fn decode_cmp_high_reg() {
        // CMP R0, R8 = 0x4540 (op=01, D=0, Rm=1000, Rd_lo=000)
        let insn = decode(0x4540, None).unwrap();
        assert_eq!(insn, DecodedInsn::CmpRegHigh { rn: 0, rm: 8 });
    }

    #[test]
    fn decode_mov_pc_lr() {
        // MOV PC, LR = 0x46F7 (op=10, D=1, Rm=1110, Rd_lo=111) → rd=15, rm=14
        let insn = decode(0x46F7, None).unwrap();
        assert_eq!(insn, DecodedInsn::MovRegHigh { rd: 15, rm: 14 });
    }

    // --- Shift (imm) ---

    #[test]
    fn decode_lsls_r0_r1_imm5() {
        // LSLS R0, R1, #4 = 0x0108
        let insn = decode(0x0108, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LslImm {
                rd: 0,
                rm: 1,
                imm5: 4
            }
        );
    }

    #[test]
    fn decode_lsrs_r0_r1_imm5() {
        // LSRS R0, R1, #4 = 0x0908
        let insn = decode(0x0908, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LsrImm {
                rd: 0,
                rm: 1,
                imm5: 4
            }
        );
    }

    #[test]
    fn decode_asrs_r0_r1_imm5() {
        // ASRS R0, R1, #4 = 0x1108
        let insn = decode(0x1108, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::AsrImm {
                rd: 0,
                rm: 1,
                imm5: 4
            }
        );
    }

    // --- Data processing (register) ---

    #[test]
    fn decode_ands_r0_r1() {
        // ANDS R0, R1 = 0x4008
        let insn = decode(0x4008, None).unwrap();
        assert_eq!(insn, DecodedInsn::AndReg { rdn: 0, rm: 1 });
    }

    #[test]
    fn decode_orrs_r0_r1() {
        // ORRS R0, R1 = 0x4308
        let insn = decode(0x4308, None).unwrap();
        assert_eq!(insn, DecodedInsn::OrrReg { rdn: 0, rm: 1 });
    }

    #[test]
    fn decode_muls_r0_r1() {
        // MULS R0, R1 = 0x4348
        let insn = decode(0x4348, None).unwrap();
        assert_eq!(insn, DecodedInsn::MulReg { rdn: 0, rn: 1 });
    }

    #[test]
    fn decode_mvns_r0_r1() {
        // MVNS R0, R1 = 0x43C8
        let insn = decode(0x43C8, None).unwrap();
        assert_eq!(insn, DecodedInsn::MvnReg { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_lsls_reg() {
        // LSLS R0, R1 = 0x4088
        let insn = decode(0x4088, None).unwrap();
        assert_eq!(insn, DecodedInsn::LslReg { rdn: 0, rs: 1 });
    }

    #[test]
    fn decode_rsbs_neg() {
        // RSBS R0, R1, #0 (NEG R0, R1) = 0x4248
        let insn = decode(0x4248, None).unwrap();
        assert_eq!(insn, DecodedInsn::RsbImm { rd: 0, rn: 1 });
    }

    // --- Extend / Reverse ---

    #[test]
    fn decode_sxth() {
        // SXTH R0, R1 = 0xB208
        let insn = decode(0xB208, None).unwrap();
        assert_eq!(insn, DecodedInsn::Sxth { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_uxtb() {
        // UXTB R0, R1 = 0xB2C8
        let insn = decode(0xB2C8, None).unwrap();
        assert_eq!(insn, DecodedInsn::Uxtb { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_rev() {
        // REV R0, R1 = 0xBA08
        let insn = decode(0xBA08, None).unwrap();
        assert_eq!(insn, DecodedInsn::Rev { rd: 0, rm: 1 });
    }

    #[test]
    fn decode_revsh() {
        // REVSH R0, R1 = 0xBAC8
        let insn = decode(0xBAC8, None).unwrap();
        assert_eq!(insn, DecodedInsn::Revsh { rd: 0, rm: 1 });
    }

    // --- Load/store single rejection paths (Step 9 defensive decoding) ---

    #[test]
    fn decode_ldr_literal_t2_positive() {
        // LDR.W R0, [PC, #0x100] (U=1): hw1 = 11111000 1 10 1 1111 = 0xF8DF
        // hw2 = Rt=0 : imm12=0x100 = 0x0100
        let insn = decode(0xF8DF, Some(0x0100)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LoadStoreLiteral {
                op: LoadStoreOp::Ldr,
                rt: 0,
                imm: 0x100,
            }
        );
    }

    #[test]
    fn decode_ldr_literal_t2_negative() {
        // LDR.W R0, [PC, #-4] (U=0): hw1 = 11111000 0 10 1 1111 = 0xF85F
        // hw2 = Rt=0 : imm12=4 = 0x0004 → signed imm = -4
        let insn = decode(0xF85F, Some(0x0004)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LoadStoreLiteral {
                op: LoadStoreOp::Ldr,
                rt: 0,
                imm: -4,
            }
        );
    }

    #[test]
    fn halfword_hint_addressing_forms() {
        for prefix in [0xf830, 0xf930] {
            for rn in 0..16 {
                for offset in 0..4096 {
                    for u in [0, 0x80] {
                        let hw1 = prefix | u | rn;
                        let hw2 = 0xf000 | offset;
                        let expected =
                            if rn == 15 || u != 0 || matches!(offset,0..=63|0xc00..=0xcff) {
                                DecodedInsn::PreloadHint
                            } else {
                                DecodedInsn::Undefined { halfword: hw1 }
                            };
                        assert_eq!(
                            decode(hw1, Some(hw2)).unwrap(),
                            expected,
                            "{hw1:04x} {hw2:04x}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn decode_pld_immediate_is_preload_hint() {
        // PLD [R1, #0]: hw1 = 11111000 1 00 1 0001 = 0xF891,
        // hw2 = Rt=15 : imm12=0 = 0xF000
        let insn = decode(0xF891, Some(0xF000)).unwrap();
        assert_eq!(insn, DecodedInsn::PreloadHint);
    }

    #[test]
    fn decode_ldr_t3_word_rt_pc_is_load_write_pc() {
        // LDR.W PC, [R1] (Rt=15, size=word) is LoadWritePC — an
        // interworking branch, not a memory hint. hw1 = 0xF8D1 (size=10 word),
        // hw2 = 0xF000.
        let insn = decode(0xF8D1, Some(0xF000)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LoadStoreImm {
                op: LoadStoreOp::Ldr,
                rt: 15,
                rn: 1,
                imm: 0,
                index: true,
                wback: false,
                unpriv: false,
            }
        );
        // STR.W with Rt=15 stays reserved.
        let insn = decode(0xF8C1, Some(0xF000)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    #[test]
    fn decode_t4_p1u1w0_is_the_unprivileged_family() {
        // LDRT r0, [r1, #4] / STRBT r0, [r2] / LDRSHT r3, [r1, #4]
        for (hw1, hw2, op, rt, rn, imm) in [
            (0xF851, 0x0E04, LoadStoreOp::Ldr, 0, 1, 4),
            (0xF802, 0x0E00, LoadStoreOp::Strb, 0, 2, 0),
            (0xF931, 0x3E04, LoadStoreOp::Ldrsh, 3, 1, 4),
        ] {
            assert_eq!(
                decode(hw1, Some(hw2)).unwrap(),
                DecodedInsn::LoadStoreImm {
                    op,
                    rt,
                    rn,
                    imm,
                    index: true,
                    wback: false,
                    unpriv: true,
                },
                "{hw1:#06x} {hw2:#06x}"
            );
        }
        // The other T4 forms (P:U:W = 100 negative offset, 111 pre-index)
        // stay privileged.
        for hw2 in [0x0C04u16, 0x0F04] {
            let insn = decode(0xF851, Some(hw2)).unwrap();
            assert!(
                matches!(insn, DecodedInsn::LoadStoreImm { unpriv: false, .. }),
                "{insn:?}"
            );
        }
    }

    #[test]
    fn decode_str_with_rn_pc_rejected() {
        // STR with Rn=PC is reserved — no PC-relative stores exist.
        // hw1 = 11111000 1 10 0 1111 = 0xF8CF, hw2 = 0x0100
        let insn = decode(0xF8CF, Some(0x0100)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    #[test]
    fn decode_ldr_t4_p0_w0_rejected() {
        // P=0, W=0 in the T4 imm8 encoding is reserved for LDRT / PLI — not
        // supported in Step 9.
        // hw1 = 0xF851, hw2 = Rt=0 : 1 : P=0 : U=1 : W=0 : imm8=4
        //              = 0_0000_1_0_1_0_0000_0100 = 0x0A04
        let insn = decode(0xF851, Some(0x0A04)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    #[test]
    fn decode_ldr_t4_rt_eq_rn_writeback_rejected() {
        // LDR R1, [R1, #4]! with wback is UNPREDICTABLE per ARMv8-M.
        // hw1 = 0xF851 (Rn=1), hw2 = Rt=1 : 1111 : imm8=4 = 0x1F04
        let insn = decode(0xF851, Some(0x1F04)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    // --- Load/Store ---

    #[test]
    fn decode_ldr_imm5() {
        // LDR R0, [R1, #0] = 0x6808
        let insn = decode(0x6808, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LdrImm {
                rt: 0,
                rn: 1,
                imm5: 0
            }
        );
    }

    #[test]
    fn decode_str_imm5() {
        // STR R0, [R1, #4] = 0x6048
        let insn = decode(0x6048, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::StrImm {
                rt: 0,
                rn: 1,
                imm5: 1
            }
        );
    }

    #[test]
    fn decode_ldrb_imm5() {
        // LDRB R0, [R1, #2] = 0x7888
        let insn = decode(0x7888, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LdrbImm {
                rt: 0,
                rn: 1,
                imm5: 2
            }
        );
    }

    #[test]
    fn decode_ldrh_imm5() {
        // LDRH R0, [R1, #2] = 0x8848 (imm5=1, scale by 2)
        let insn = decode(0x8848, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LdrhImm {
                rt: 0,
                rn: 1,
                imm5: 1
            }
        );
    }

    #[test]
    fn decode_ldr_reg() {
        // LDR R0, [R1, R2] = 0x5888
        let insn = decode(0x5888, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LdrReg {
                rt: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_ldrsb_reg() {
        // LDRSB R0, [R1, R2] = 0x5688
        let insn = decode(0x5688, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::LdrsbReg {
                rt: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_ldr_sp() {
        // LDR R0, [SP, #0] = 0x9800
        let insn = decode(0x9800, None).unwrap();
        assert_eq!(insn, DecodedInsn::LdrSpImm { rt: 0, imm8: 0 });
    }

    #[test]
    fn decode_ldr_literal() {
        // LDR R0, [PC, #0] = 0x4800
        let insn = decode(0x4800, None).unwrap();
        assert_eq!(insn, DecodedInsn::LdrLiteral { rt: 0, imm8: 0 });
    }

    #[test]
    fn decode_adr() {
        // ADR R0, #0 = 0xA000
        let insn = decode(0xA000, None).unwrap();
        assert_eq!(insn, DecodedInsn::Adr { rd: 0, imm8: 0 });
    }

    #[test]
    fn decode_add_sp_imm() {
        // ADD R0, SP, #0 = 0xA800
        let insn = decode(0xA800, None).unwrap();
        assert_eq!(insn, DecodedInsn::AddSpImm { rd: 0, imm8: 0 });
    }

    #[test]
    fn decode_add_sp_sp() {
        // ADD SP, SP, #4 = 0xB001 (imm7=1, scale 4)
        let insn = decode(0xB001, None).unwrap();
        assert_eq!(insn, DecodedInsn::AddSpSp { imm7: 1 });
    }

    #[test]
    fn decode_sub_sp_sp() {
        // SUB SP, SP, #4 = 0xB081
        let insn = decode(0xB081, None).unwrap();
        assert_eq!(insn, DecodedInsn::SubSpSp { imm7: 1 });
    }

    #[test]
    fn decode_push() {
        // PUSH {R0, R4, LR} = 0xB511
        let insn = decode(0xB511, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Push {
                register_list: 0x11,
                lr: true
            }
        );
    }

    #[test]
    fn decode_pop() {
        // POP {R0, R4, PC} = 0xBD11
        let insn = decode(0xBD11, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Pop {
                register_list: 0x11,
                pc: true
            }
        );
    }

    #[test]
    fn decode_stm() {
        // STMIA R0!, {R1, R2} = 0xC006
        let insn = decode(0xC006, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Stm {
                rn: 0,
                register_list: 0x06
            }
        );
    }

    #[test]
    fn decode_ldm() {
        // LDMIA R0!, {R1, R2} = 0xC806
        let insn = decode(0xC806, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Ldm {
                rn: 0,
                register_list: 0x06
            }
        );
    }

    // --- Branch ---

    #[test]
    fn decode_bcond_forward() {
        // BEQ +8 (cond=0, imm8=3 → offset 6 after shift, +2 for arch_pc fudge handled in exec)
        // Encoding: 1101 0000 iiiiiiii
        // 0xD003 → offset = sign_extend(3,8)<<1 = 6
        let insn = decode(0xD003, None).unwrap();
        assert_eq!(insn, DecodedInsn::BranchCond { cond: 0, imm8: 6 });
    }

    #[test]
    fn decode_bcond_backward() {
        // BNE -4: cond=1, imm8=0xFD (sign-extended = -3, <<1 = -6)
        let insn = decode(0xD1FD, None).unwrap();
        assert_eq!(insn, DecodedInsn::BranchCond { cond: 1, imm8: -6 });
    }

    #[test]
    fn decode_svc() {
        // SVC #42 = 0xDF2A
        let insn = decode(0xDF2A, None).unwrap();
        assert_eq!(insn, DecodedInsn::Svc { imm8: 42 });
    }

    #[test]
    fn decode_buncond_forward() {
        // B +6: 11100 00000000011 = 0xE003, offset = 6
        let insn = decode(0xE003, None).unwrap();
        assert_eq!(insn, DecodedInsn::BranchUncond { imm11: 6 });
    }

    #[test]
    fn decode_buncond_backward() {
        // B -4: 11100 11111111110 = 0xE7FE — wait, let me compute.
        // imm11 = 0x7FD gives sign_extend(0x7FD,11) = -3, <<1 = -6
        // So encoding for offset -6 is 11100 111 1111 1101 = 0xE7FD
        let insn = decode(0xE7FD, None).unwrap();
        assert_eq!(insn, DecodedInsn::BranchUncond { imm11: -6 });
    }

    #[test]
    fn decode_bx() {
        // BX R1 = 0x4708 (op=11, D=0, Rm=0001, rd_lo=000 — but for BX/BLX, Rd field unused)
        let insn = decode(0x4708, None).unwrap();
        assert_eq!(insn, DecodedInsn::Bx { rm: 1 });
    }

    #[test]
    fn decode_blx() {
        // BLX R1 = 0x4788 (op=11, bit 7 = 1, Rm=0001)
        let insn = decode(0x4788, None).unwrap();
        assert_eq!(insn, DecodedInsn::Blx { rm: 1 });
    }

    // --- Wide branches (Step 10) ---

    #[test]
    fn decode_beq_w_positive() {
        // BEQ.W +0x100 = 0xF000 0x8080
        let insn = decode(0xF000, Some(0x8080)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::BranchCondWide {
                cond: 0,
                offset: 0x100
            }
        );
    }

    #[test]
    fn decode_beq_w_negative() {
        // BEQ.W -4: 21-bit signed offset = -4 = 0x1FFFFC
        // Encoded as S=1, J2=1, J1=1, imm6=0x3F, imm11=0x7FE
        // hw1 = 11110_1_0000_111111 = 0xF43F
        // hw2 = 10_1_0_1_11111111110 = 0xAFFE
        let insn = decode(0xF43F, Some(0xAFFE)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::BranchCondWide {
                cond: 0,
                offset: -4
            }
        );
    }

    #[test]
    fn decode_b_w_t4_positive() {
        // B.W +0x200 = 0xF000 0xB900
        let insn = decode(0xF000, Some(0xB900)).unwrap();
        assert_eq!(insn, DecodedInsn::BranchUncondWide { offset: 0x200 });
    }

    #[test]
    fn decode_b_w_t4_negative() {
        // B.W -4 = 0xF7FF 0xBFFE
        let insn = decode(0xF7FF, Some(0xBFFE)).unwrap();
        assert_eq!(insn, DecodedInsn::BranchUncondWide { offset: -4 });
    }

    #[test]
    fn decode_b_w_t3_cond_al_rejected() {
        // B<cond>.W with cond=1110 (AL) is reserved — must return Undefined.
        // hw1 = 11110 0 1110 000000 = 0xF380, hw2 = 0x8080
        let insn = decode(0xF380, Some(0x8080)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    #[test]
    fn decode_b_w_t3_cond_1111_rejected() {
        // B<cond>.W with cond=1111 is reserved. Note hw1=0xF3C0 = MSR space,
        // but hw2 has bit 12 = 0 so it's the branch path, which rejects.
        // Actually 0xF3C0 with hw2[15:14]=10 and hw2[12]=0 lands in the B.W
        // dispatch after MRS/MSR/DMB checks, and cond=1111 triggers rejection.
        let insn = decode(0xF3C0, Some(0x8080)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    // --- CBZ / CBNZ (Step 10) ---

    #[test]
    fn decode_cbz_small() {
        // CBZ R0, +4 = 0xB110
        let insn = decode(0xB110, None).unwrap();
        assert_eq!(insn, DecodedInsn::Cbz { rn: 0, offset: 4 });
    }

    #[test]
    fn decode_cbnz_small() {
        // CBNZ R1, +8 = 0xB921
        let insn = decode(0xB921, None).unwrap();
        assert_eq!(insn, DecodedInsn::Cbnz { rn: 1, offset: 8 });
    }

    #[test]
    fn decode_cbz_max_offset() {
        // CBZ R0, +0x7E (max forward, i=1, imm5=0x1F, Rn=0)
        // Bits: 1011 0 0 1 1 11111 000 = 1011_0011_1111_1000 = 0xB3F8
        let insn = decode(0xB3F8, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Cbz {
                rn: 0,
                offset: 0x7E
            }
        );
    }

    #[test]
    fn decode_cbnz_with_i_bit_set() {
        // CBNZ R3, +0x50 (i=1, imm5=01000 → offset = (1<<6)|(8<<1) = 80 = 0x50)
        // Bits: 1011 1 0 1 1 01000 011 = 1011_1011_0100_0011 = 0xBB43
        let insn = decode(0xBB43, None).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Cbnz {
                rn: 3,
                offset: 0x50
            }
        );
    }

    // --- Integer divide (Step 11) ---

    #[test]
    fn decode_sdiv_basic() {
        // SDIV R0, R1, R2: hw1 = 0xFB91, hw2 = 0xF0F2
        let insn = decode(0xFB91, Some(0xF0F2)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Sdiv {
                rd: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_udiv_basic() {
        // UDIV R0, R1, R2: hw1 = 0xFBB1, hw2 = 0xF0F2
        let insn = decode(0xFBB1, Some(0xF0F2)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Udiv {
                rd: 0,
                rn: 1,
                rm: 2
            }
        );
    }

    #[test]
    fn decode_sdiv_high_regs() {
        // SDIV R7, R3, R12: hw1 = 0xFB93 (Rn=3), hw2 = Rd=7, Rm=12 = F7FC
        let insn = decode(0xFB93, Some(0xF7FC)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Sdiv {
                rd: 7,
                rn: 3,
                rm: 12
            }
        );
    }

    #[test]
    fn decode_divide_malformed_hw2_is_undefined() {
        // SDIV-shaped hw1 but hw2[7:4] != 1111 should NOT decode as SDIV
        // (this would be e.g. a multiply variant). Verify it returns Undefined.
        let insn = decode(0xFB91, Some(0xF0E2)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    #[test]
    fn decode_umull_shaped_is_not_udiv() {
        // UMULL has hw1 = 0xFBAx (bit 4 = 0), different from UDIV (0xFBBx).
        // With SDIV/UDIV-shaped hw2 (0xF0F2), this must not misdecode.
        // UMULL is not yet supported, so expect Undefined.
        let insn = decode(0xFBA1, Some(0xF0F2)).unwrap();
        assert!(matches!(insn, DecodedInsn::Undefined { .. }));
    }

    #[test]
    fn decode_bl_zero() {
        // BL offset 0 (falls through to next instruction):
        // S=0, imm10=0, J1=1, J2=1, imm11=0 → I1=0, I2=0 → imm=0
        // hw1 = 11110_0_0000000000 = 0xF000
        // hw2 = 11_1_1_1_00000000000 = 0xF800
        let insn = decode(0xF000, Some(0xF800)).unwrap();
        assert_eq!(insn, DecodedInsn::Bl { offset: 0 });
    }

    #[test]
    fn decode_bl_positive() {
        // BL offset 0x100:
        // imm11 = 0x80 (bits 11:1 = 0x100 >> 1 = 0x80)
        // hw2 = 11_1_1_1_00010000000 = 0xF880
        let insn = decode(0xF000, Some(0xF880)).unwrap();
        assert_eq!(insn, DecodedInsn::Bl { offset: 0x100 });
    }

    // --- Miscellaneous / hints ---

    #[test]
    fn decode_nop() {
        assert_eq!(decode(0xBF00, None).unwrap(), DecodedInsn::Nop);
    }

    #[test]
    fn decode_yield() {
        assert_eq!(decode(0xBF10, None).unwrap(), DecodedInsn::Yield);
    }

    #[test]
    fn decode_wfe() {
        assert_eq!(decode(0xBF20, None).unwrap(), DecodedInsn::Wfe);
    }

    #[test]
    fn decode_wfi() {
        assert_eq!(decode(0xBF30, None).unwrap(), DecodedInsn::Wfi);
    }

    #[test]
    fn decode_sev() {
        assert_eq!(decode(0xBF40, None).unwrap(), DecodedInsn::Sev);
    }

    #[test]
    fn decode_cpsie() {
        // CPSIE i = 0xB662
        assert_eq!(decode(0xB662, None).unwrap(), DecodedInsn::Cpsie);
    }

    #[test]
    fn decode_cpsid() {
        // CPSID i = 0xB672
        assert_eq!(decode(0xB672, None).unwrap(), DecodedInsn::Cpsid);
    }

    #[test]
    fn decode_bkpt() {
        // BKPT #0x42 = 0xBE42
        let insn = decode(0xBE42, None).unwrap();
        assert_eq!(insn, DecodedInsn::Bkpt { imm8: 0x42 });
    }

    #[test]
    fn decode_it_eq() {
        // IT EQ = 0xBF08: firstcond=0 (EQ), mask=0b1000 (single instruction)
        assert_eq!(
            decode(0xBF08, None).unwrap(),
            DecodedInsn::It {
                firstcond: 0,
                mask: 0b1000
            }
        );
    }

    #[test]
    fn decode_ite_eq() {
        // ITE EQ = 0xBF0C: firstcond=0 (EQ), mask=0b1100 (2 instructions, T then E)
        assert_eq!(
            decode(0xBF0C, None).unwrap(),
            DecodedInsn::It {
                firstcond: 0,
                mask: 0b1100
            }
        );
    }

    #[test]
    fn decode_itt_ne() {
        // ITT NE = 0xBF14: firstcond=1 (NE), mask=0b0100 (2 instructions, T then T)
        // mask bit [3] = NOT firstcond[0] = 0 since firstcond[0] = 1 → T means same as firstcond
        // Actually: bit [3] = firstcond[0] XOR (0 for T, 1 for E). For T with firstcond=NE(cond[0]=1),
        // mask[3] = 1 XOR 0 = 1... hmm let me re-check.
        // Per ARM: the bit at position 3 of mask is the low bit of the cond for instruction 2.
        // ITT NE: both instructions use NE (cond[0]=1). ITSTATE after IT instruction has cond[0]=1
        // for the first insn. After ITAdvance, the low bit of cond should still be 1 (for NE again).
        // mask = 0b0100 gives ITAdvance shifting 00100 → 01000, so bit 4 of ITSTATE is 0... wrong.
        // Actually ITT NE encodes mask = 0b1100: after IT exec, ITSTATE = 0001_1100,
        // first insn cond = 0001 = NE, ITAdvance shifts 11100 → 11000, ITSTATE = 0001_1000,
        // second insn cond = 0001 = NE. So mask for ITT NE is 0b1100, not 0b0100.
        // Correct encoding: 0xBF1C.
        assert_eq!(
            decode(0xBF1C, None).unwrap(),
            DecodedInsn::It {
                firstcond: 1,
                mask: 0b1100
            }
        );
    }

    #[test]
    fn decode_cpsie_f_decodes_faultmask_clear() {
        // CPSIE f (0xB661, low 3 bits = 001 = F flag). ARMv8-M Mainline
        // implements this on RP2350 — IM=0, F=1 ⇒ FAULTMASK := 0.
        assert_eq!(decode(0xB661, None).unwrap(), DecodedInsn::CpsieF);
    }

    #[test]
    fn decode_cpsid_f_decodes_faultmask_set() {
        // CPSID f (0xB671): IM=1, F=1 ⇒ FAULTMASK := 1.
        assert_eq!(decode(0xB671, None).unwrap(), DecodedInsn::CpsidF);
    }

    #[test]
    fn decode_cpsie_if_decodes_combined_clear() {
        // CPSIE if (0xB663): IM=0, I=F=1.
        assert_eq!(decode(0xB663, None).unwrap(), DecodedInsn::CpsieIf);
    }

    #[test]
    fn decode_cpsid_if_decodes_combined_set() {
        // CPSID if (0xB673): IM=1, I=F=1.
        assert_eq!(decode(0xB673, None).unwrap(), DecodedInsn::CpsidIf);
    }

    #[test]
    fn decode_cps_with_a_flag_is_undefined() {
        // CPSIE a (0xB664): bit 2 = A, not implemented on RP2350.
        assert!(matches!(
            decode(0xB664, None).unwrap(),
            DecodedInsn::Undefined { .. }
        ));
    }

    #[test]
    fn decode_cps_with_zero_flags_is_undefined() {
        // CPSIE/CPSID with AIF=000 is UNPREDICTABLE per the ARM ARM —
        // the decoder surfaces it as Undefined.
        assert!(matches!(
            decode(0xB660, None).unwrap(),
            DecodedInsn::Undefined { .. }
        ));
    }

    // --- MRS / MSR / barriers (32-bit) ---

    #[test]
    fn decode_mrs_primask() {
        // MRS R0, PRIMASK: F3EF 8010 (rd=0, sysm=0x10=16)
        let insn = decode(0xF3EF, Some(0x8010)).unwrap();
        assert_eq!(insn, DecodedInsn::Mrs { rd: 0, sysm: 16 });
    }

    #[test]
    fn decode_security_extension_instructions() {
        assert_eq!(decode(0x470c, None).unwrap(), DecodedInsn::Bxns { rm: 1 });
        assert_eq!(decode(0x478c, None).unwrap(), DecodedInsn::Blxns { rm: 1 });
        for low in [0, 1, 2, 3, 5, 6, 7] {
            assert_eq!(
                decode(0x4708 | low, None).unwrap(),
                DecodedInsn::Bx { rm: 1 }
            );
            assert_eq!(
                decode(0x4788 | low, None).unwrap(),
                DecodedInsn::Blx { rm: 1 }
            );
        }
        assert_eq!(decode(0xe97f, Some(0xe97f)).unwrap(), DecodedInsn::Sg);
        assert_eq!(
            decode(0xf3ef, Some(0x8088)).unwrap(),
            DecodedInsn::Mrs { rd: 0, sysm: 0x88 }
        );
        assert_eq!(
            decode(0xf380, Some(0x8888)).unwrap(),
            DecodedInsn::Msr {
                rn: 0,
                sysm: 0x88,
                mask: 2
            }
        );
    }

    #[test]
    fn decode_msr_primask() {
        // MSR PRIMASK, R0: F380 8810 (rn=0, sysm=0x10)
        let insn = decode(0xF380, Some(0x8810)).unwrap();
        assert_eq!(
            insn,
            DecodedInsn::Msr {
                rn: 0,
                sysm: 16,
                mask: 0b10
            }
        );
    }

    #[test]
    fn decode_dmb() {
        assert_eq!(decode(0xF3BF, Some(0x8F5F)).unwrap(), DecodedInsn::Dmb);
    }

    #[test]
    fn decode_dsb() {
        assert_eq!(decode(0xF3BF, Some(0x8F4F)).unwrap(), DecodedInsn::Dsb);
    }

    #[test]
    fn decode_isb() {
        assert_eq!(decode(0xF3BF, Some(0x8F6F)).unwrap(), DecodedInsn::Isb);
    }

    #[test]
    fn sign_extend_basic() {
        assert_eq!(sign_extend(5, 8), 5);
        assert_eq!(sign_extend(0xFF, 8), -1);
        assert_eq!(sign_extend(0xFD, 8), -3);
        assert_eq!(sign_extend(0x7FD, 11), -3);
    }

    // --- ThumbExpandImm ---

    #[test]
    fn thumb_expand_imm_zero_extend() {
        // imm12 = 0b0000_0000_0042 (top2=00, pattern=00, byte=0x42)
        assert_eq!(thumb_expand_imm_c(0x042, false), (0x0000_0042, false));
    }

    #[test]
    fn thumb_expand_imm_replicate_halfwords() {
        // imm12 = 0b0001_0000_0042 (top2=00, pattern=01, byte=0x42)
        let (v, c) = thumb_expand_imm_c(0x142, false);
        assert_eq!(v, 0x0042_0042);
        assert!(!c);
    }

    #[test]
    fn thumb_expand_imm_replicate_byte_even() {
        // imm12 = 0b0010_0000_0042 (top2=00, pattern=10, byte=0x42)
        let (v, c) = thumb_expand_imm_c(0x242, false);
        assert_eq!(v, 0x4200_4200);
        assert!(!c);
    }

    #[test]
    fn thumb_expand_imm_replicate_byte_all() {
        // imm12 = 0b0011_0000_0042 (top2=00, pattern=11, byte=0x42)
        let (v, c) = thumb_expand_imm_c(0x342, true);
        assert_eq!(v, 0x4242_4242);
        assert!(c); // special case preserves carry_in
    }

    #[test]
    fn thumb_expand_imm_rotated_no_shift() {
        // top2 != 00 → rotation case
        // imm12 = 01000_0000000 (shift=8, bit7..0 = 0) → unrotated=0x80, ROR by 8 = 0x8000_0000
        let (v, c) = thumb_expand_imm_c(0b01000_0000000, false);
        assert_eq!(v, 0x8000_0000);
        assert!(c); // bit 31 set
    }

    #[test]
    fn thumb_expand_imm_rotated_example() {
        // imm12 = 0b01111_0000001 (shift=15, low7 = 0000001)
        // unrotated = 0x80 | 0x01 = 0x81 = 1000_0001
        // ROR 15 → the two set bits (7 and 0) rotate right by 15
        let (v, _) = thumb_expand_imm_c(0b01111_0000001, false);
        // Bit 7 at position 7 → rotated to position (7 - 15) mod 32 = 24
        // Bit 0 at position 0 → rotated to position (0 - 15) mod 32 = 17
        let expected = (1u32 << 24) | (1u32 << 17);
        assert_eq!(v, expected);
    }

    #[test]
    fn thumb_expand_imm_special_case_preserves_carry() {
        // Special case (top2==00) must not touch carry
        assert!(thumb_expand_imm_c(0x042, true).1);
        assert!(!thumb_expand_imm_c(0x042, false).1);
    }

    #[test]
    fn thumb_expand_imm_convenience_wrapper() {
        assert_eq!(thumb_expand_imm(0x042), 0x0000_0042);
        assert_eq!(thumb_expand_imm(0x342), 0x4242_4242);
    }

    #[test]
    fn is_32bit_prefix_examples() {
        assert!(is_32bit_prefix(0xF000));
        assert!(!is_32bit_prefix(0x202A));
        assert!(is_32bit_prefix(0xE800));
        assert!(!is_32bit_prefix(0xE000));
    }

    #[test]
    fn decode_32bit_needs_second_halfword() {
        let result = decode(0xF000, None);
        assert_eq!(result, Err(DecodeError::Need32BitHalfword));
    }

    // ----- Coprocessor / FPU stub decoding --------------------------------

    /// Assemble a 32-bit Thumb-2 instruction from two halfwords and decode it.
    fn decode_t32(hw1: u16, hw2: u16) -> DecodedInsn {
        decode(hw1, Some(hw2)).unwrap()
    }

    #[test]
    fn coproc_cp10_vmov_to_fp_decodes_as_vmov_single_reg() {
        // CP10 single-register transfer, op=0 (Rt -> Sn). FPU PoC step F1
        // lifts this out of the generic stub.
        // hw1: 1110_1110_0000_0001 = 0xEE01 (Vn=1, op=0)
        // hw2: 0001_1010_0001_0000 = 0x1A10 (Rt=1, coproc=10, N=0 → Sn=2)
        let insn = decode_t32(0xEE01, 0x1A10);
        assert_eq!(
            insn,
            DecodedInsn::VmovSingleReg {
                to_arm: false,
                sn: 2,
                rt: 1,
            }
        );
        assert_eq!(insn.kind(), InsnKind::VmovSingleReg);
    }

    #[test]
    fn coproc_cp10_vmov_from_fp_decodes_as_vmov_single_reg() {
        // CP10 single-register transfer, op=1 (Sn -> Rt; L bit at hw1[4]=1).
        // hw1: 1110_1110_0001_0001 = 0xEE11 (Vn=1)
        // hw2: 0011_1010_0001_0000 = 0x3A10 (Rt=3, N=0 → Sn=2)
        let insn = decode_t32(0xEE11, 0x3A10);
        assert_eq!(
            insn,
            DecodedInsn::VmovSingleReg {
                to_arm: true,
                sn: 2,
                rt: 3,
            }
        );
    }

    #[test]
    fn coproc_vmrs_apsr_decodes_as_vmrs_rt15() {
        // VMRS APSR_nzcv, FPSCR encodes Rt=15 (executed form: APSR transfer).
        // 1110_1110_1111_0001 | 1111_1010_0001_0000 = 0xEEF1 0xFA10
        let insn = decode_t32(0xEEF1, 0xFA10);
        assert_eq!(insn, DecodedInsn::Vmrs { rt: 15 });
    }

    #[test]
    fn coproc_cp11_mrrc_shape_is_vmov_to_two_core_registers() {
        // MRRC p11, #1, r2, r4, c5 (L=1, Rt2=hw1[3:0]=4, Rt=hw2[15:12]=2)
        // is the 64-bit transfer VMOV r2, r4, d5.
        // hw1: 1110_1100_0101_0100 = 0xEC54
        // hw2: 0010_1011_0001_0101 = 0x2B15
        let insn = decode_t32(0xEC54, 0x2B15);
        assert_eq!(
            insn,
            DecodedInsn::Vmov2 {
                to_arm: true,
                rt: 2,
                rt2: 4,
                sm: 10,
            }
        );
    }

    #[test]
    fn coproc_cp11_mcrr_shape_is_vmov_from_two_core_registers() {
        // MCRR p11, #1, r2, r4, c5 (L=0) = VMOV d5, r2, r4.
        // hw1: 1110_1100_0100_0100 = 0xEC44
        // hw2: 0010_1011_0001_0101 = 0x2B15
        let insn = decode_t32(0xEC44, 0x2B15);
        assert_eq!(
            insn,
            DecodedInsn::Vmov2 {
                to_arm: false,
                rt: 2,
                rt2: 4,
                sm: 10,
            }
        );
    }

    #[test]
    fn coproc_cp10_stc_form_decodes_as_vstr() {
        // The STC-to-CP10 single-register offset encoding *is* VSTR.32.
        // STC p10, c0, [r1, #16] → VSTR.32 S0, [R1, #16].
        // hw1=`1110_1101_1000_0001`=0xED81 (P=1,U=1,D=0,W=0,L=0,Rn=1)
        // hw2=`0000_1010_0000_0100`=0x0A04 (Vd=0, coproc=10, imm8=4 → +16)
        let insn = decode_t32(0xED81, 0x0A04);
        assert_eq!(
            insn,
            DecodedInsn::Vstr {
                sd: 0,
                rn: 1,
                imm: 16,
            }
        );
    }

    #[test]
    fn coproc_cp10_vadd_decodes_as_vadd_f32() {
        // VFP single-prec data-processing VADD.F32 S0,S0,S0
        // 1110_1110_0011_0000 0000_1010_0000_0000 = 0xEE30 0x0A00
        // hw2[4]=0 → data-processing form.
        let insn = decode_t32(0xEE30, 0x0A00);
        assert_eq!(
            insn,
            DecodedInsn::VaddF32 {
                sd: 0,
                sn: 0,
                sm: 0,
            }
        );
    }

    #[test]
    fn coproc_64bit_vmov_from_fpu_decodes() {
        // VMOV r1, r2, d3 → MRRC-shape with coproc=11 (64-bit transfer, P=0).
        // Before the FPv5 completeness work this was a silent CoprocStub
        // that zeroed r1/r2.
        // hw1=`1110_1100_0101_0010`=0xEC52 (Rt2=2), hw2=`0001_1011_0001_0011`=0x1B13 (Rt=1, D3)
        let insn = decode_t32(0xEC52, 0x1B13);
        assert_eq!(
            insn,
            DecodedInsn::Vmov2 {
                to_arm: true,
                rt: 1,
                rt2: 2,
                sm: 6,
            }
        );
    }

    // ----- Lossless non-FP coprocessor decode (Phase R-4 coproc Step 0) ---
    //
    // Every halfword pair below was produced by
    // `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` from the mnemonic in the
    // comment — no hand-assembled words.

    #[test]
    fn coproc_cp0_mrc_decodes_losslessly() {
        // mrc p0, #0, r3, c1, c0, #0 → EE11 3010. Before Step 0 this was a
        // field-dropping CoprocStub; CP0 (GPIOC) now keeps every field.
        let insn = decode_t32(0xEE11, 0x3010);
        assert_eq!(
            insn,
            DecodedInsn::Mrc {
                two: false,
                coproc: 0,
                opc1: 0,
                crn: 1,
                rt: 3,
                opc2: 0,
                crm: 0,
            }
        );
        assert_eq!(insn.kind(), InsnKind::Mrc);
        assert_eq!(insn.width(), 4);
    }

    #[test]
    fn coproc_mcr_mrc_assembler_vectors() {
        let mcr = |two, coproc, opc1, crn, rt, opc2, crm| DecodedInsn::Mcr {
            two,
            coproc,
            opc1,
            crn,
            rt,
            opc2,
            crm,
        };
        let mrc = |two, coproc, opc1, crn, rt, opc2, crm| DecodedInsn::Mrc {
            two,
            coproc,
            opc1,
            crn,
            rt,
            opc2,
            crm,
        };
        let cases: &[(u16, u16, DecodedInsn)] = &[
            // mcr p0, #0, r3, c0, c0
            (0xEE00, 0x3010, mcr(false, 0, 0, 0, 3, 0, 0)),
            // mcr p0, #7, r12, c15, c14, #5
            (0xEEEF, 0xC0BE, mcr(false, 0, 7, 15, 12, 5, 14)),
            // mcr p4, #0, r3, c1, c0, #0
            (0xEE01, 0x3410, mcr(false, 4, 0, 1, 3, 0, 0)),
            // mrc p0, #0, r3, c0, c8
            (0xEE10, 0x3018, mrc(false, 0, 0, 0, 3, 0, 8)),
            // mrc p7, #2, r9, c3, c4, #6
            (0xEE53, 0x97D4, mrc(false, 7, 2, 3, 9, 6, 4)),
            // mrc p0, #0, APSR_nzcv, c0, c8
            (0xEE10, 0xF018, mrc(false, 0, 0, 0, 15, 0, 8)),
            // mrc p1, #0, r3, c0, c0 (unassigned CP still decodes)
            (0xEE10, 0x3110, mrc(false, 1, 0, 0, 3, 0, 0)),
            // mcr2 p0, #1, r5, c2, c3, #4
            (0xFE22, 0x5093, mcr(true, 0, 1, 2, 5, 4, 3)),
            // mrc2 p7, #0, r6, c1, c2, #3
            (0xFE11, 0x6772, mrc(true, 7, 0, 1, 6, 3, 2)),
        ];
        for &(hw1, hw2, ref want) in cases {
            assert_eq!(&decode_t32(hw1, hw2), want, "{hw1:04X} {hw2:04X}");
        }
    }

    #[test]
    fn coproc_mcrr_mrrc_assembler_vectors() {
        let mcrr = |two, coproc, opc1, rt, rt2, crm| DecodedInsn::Mcrr {
            two,
            coproc,
            opc1,
            rt,
            rt2,
            crm,
        };
        let mrrc = |two, coproc, opc1, rt, rt2, crm| DecodedInsn::Mrrc {
            two,
            coproc,
            opc1,
            rt,
            rt2,
            crm,
        };
        let cases: &[(u16, u16, DecodedInsn)] = &[
            // mcrr p0, #4, r1, r2, c0
            (0xEC42, 0x1040, mcrr(false, 0, 4, 1, 2, 0)),
            // mcrr p4, #15, r10, r11, c9
            (0xEC4B, 0xA4F9, mcrr(false, 4, 15, 10, 11, 9)),
            // mrrc p0, #0, r2, r4, c8
            (0xEC54, 0x2008, mrrc(false, 0, 0, 2, 4, 8)),
            // mrrc p5, #1, r2, r4, c5
            (0xEC54, 0x2515, mrrc(false, 5, 1, 2, 4, 5)),
            // mcrr2 p4, #2, r7, r8, c6
            (0xFC48, 0x7426, mcrr(true, 4, 2, 7, 8, 6)),
            // mrrc2 p5, #3, r9, r10, c7
            (0xFC5A, 0x9537, mrrc(true, 5, 3, 9, 10, 7)),
        ];
        for &(hw1, hw2, ref want) in cases {
            assert_eq!(&decode_t32(hw1, hw2), want, "{hw1:04X} {hw2:04X}");
        }
    }

    #[test]
    fn coproc_cdp_assembler_vectors() {
        let cdp = |two, coproc, opc1, crd, crn, crm, opc2| DecodedInsn::Cdp {
            two,
            coproc,
            opc1,
            crd,
            crn,
            crm,
            opc2,
        };
        let cases: &[(u16, u16, DecodedInsn)] = &[
            // cdp p4, #3, c1, c2, c3, #4
            (0xEE32, 0x1483, cdp(false, 4, 3, 1, 2, 3, 4)),
            // cdp p7, #15, c15, c14, c13, #7
            (0xEEFE, 0xF7ED, cdp(false, 7, 15, 15, 14, 13, 7)),
            // cdp2 p5, #1, c2, c3, c4, #5
            (0xFE13, 0x25A4, cdp(true, 5, 1, 2, 3, 4, 5)),
        ];
        for &(hw1, hw2, ref want) in cases {
            let insn = decode_t32(hw1, hw2);
            assert_eq!(&insn, want, "{hw1:04X} {hw2:04X}");
            assert_eq!(insn.kind(), InsnKind::Cdp);
        }
    }

    #[test]
    fn coproc_ldc_stc_non_fp_stay_stub_without_writeback() {
        // stc p4, c0, [r1, #16] → ED81 0404; ldc p4, c0, [r1, #-16] →
        // ED11 0404. LDC/STC are not register transfers: stub, no writes.
        for (hw1, hw2) in [(0xED81, 0x0404), (0xED11, 0x0404)] {
            assert_eq!(
                decode_t32(hw1, hw2),
                DecodedInsn::CoprocStub {
                    rt: None,
                    rt2: None,
                }
            );
        }
        // ldcl p4, c2, [r4, #-16] → ED54 2404 (P=1 U=0 D=1 W=0 L=1). This is
        // LDC, not MRRC: the pre-Step-0 stub ignored the P bit and zeroed
        // r2 / r4 here.
        assert_eq!(
            decode_t32(0xED54, 0x2404),
            DecodedInsn::CoprocStub {
                rt: None,
                rt2: None,
            }
        );
    }

    #[test]
    fn coproc_fp_space_never_decodes_as_lossless_coproc() {
        // CP10/CP11 MCR/MRC/MCRR/MRRC/CDP shapes stay with the FP decoder
        // (or its stub fallback).
        for (hw1, hw2) in [
            (0xEE11, 0x3A10), // vmov r3, s2 (CP10 MRC shape)
            (0xEC54, 0x2B15), // CP11 MRRC shape (64-bit VMOV)
            (0xEC44, 0x2B15), // CP11 MCRR shape
            (0xEEB7, 0x0AC0), // CP10 CDP shape, unimplemented VCVT
            (0xEEF0, 0x3A10), // vmrs r3, fpsid (MRC shape, unrecognised)
        ] {
            let kind = decode_t32(hw1, hw2).kind();
            assert!(
                !matches!(
                    kind,
                    InsnKind::Mcr | InsnKind::Mrc | InsnKind::Mcrr | InsnKind::Mrrc | InsnKind::Cdp
                ),
                "{hw1:04X} {hw2:04X} decoded as {kind:?}"
            );
        }
    }

    // ----- CP10/CP11 with hw1[12] (T) = 1 (0xFx prefix) --------------------
    //
    // The F1-F5 VFP instructions are all T = 0 (0xEx prefix). With T = 1
    // the CP10/CP11 space holds only the ARMv8 FP data-processing extension
    // (VSEL, VMAXNM/VMINNM, VRINT{A,N,P,M}, VCVT{A,N,P,M}, decoded by
    // `fp::decode_t1`); every other T = 1 shape (the MCR2/MRC2/MCRR2/
    // MRRC2/LDC2/STC2 rows) is UNDEFINED. Vectors from
    // `arm-none-eabi-as -mcpu=cortex-m33 -mfpu=fpv5-sp-d16`; the full
    // per-field decode is pinned in `tests/vfp_fpv5.rs`.

    #[test]
    fn fp_t1_data_processing_is_not_misdecoded_as_its_t0_twin() {
        for (hw1, hw2, kind, t0_alias) in [
            (0xFE30, 0x0A81, InsnKind::VselF32, InsnKind::VaddF32), // vselgt.f32 s0, s1, s2
            (0xFE42, 0x1A22, InsnKind::VselF32, InsnKind::VmlaF32), // vseleq.f32 s3, s4, s5
            (0xFE80, 0x0A81, InsnKind::VmaxnmF32, InsnKind::VdivF32), // vmaxnm.f32 s0, s1, s2
            (0xFE80, 0x0AC1, InsnKind::VminnmF32, InsnKind::Undefined), // vminnm.f32 s0, s1, s2
            (0xFEB8, 0x0A60, InsnKind::VrintF32, InsnKind::VcvtIntToF32), // vrinta.f32 s0, s1
            (0xFEBB, 0x0A60, InsnKind::VrintF32, InsnKind::VcvtFixed), // vrintm.f32 s0, s1
            (
                0xFEBC,
                0x0AE0,
                InsnKind::VcvtF32ToIntRm,
                InsnKind::VcvtF32ToInt,
            ), // vcvta.s32.f32 s0, s1
            (
                0xFEBF,
                0x0A60,
                InsnKind::VcvtF32ToIntRm,
                InsnKind::VcvtFixed,
            ), // vcvtm.u32.f32 s0, s1
        ] {
            assert_eq!(decode_t32(hw1, hw2).kind(), kind, "{hw1:04X} {hw2:04X}");
            // The T = 0 twin is a different (implemented) instruction —
            // what the word used to be misdecoded as.
            assert_eq!(
                decode_t32(hw1 & !0x1000, hw2).kind(),
                t0_alias,
                "{hw1:04X} {hw2:04X} T=0 twin"
            );
        }
    }

    #[test]
    fn fp_t1_transfers_are_undefined() {
        for (hw1, hw2) in [
            (0xFE00, 0x0A10), // mcr2 p10, #0, r0, c0, c0, #0
            (0xFE10, 0x0B10), // mrc2 p11, #0, r0, c0, c0, #0
            (0xFC41, 0x0A00), // mcrr2 p10, #0, r0, r1, c0
            (0xFC51, 0x0B00), // mrrc2 p11, #0, r0, r1, c0
            (0xFD90, 0x0A00), // ldc2 p10, c0, [r0]
            (0xFD80, 0x0B01), // stc2 p11, c0, [r0, #4]
        ] {
            assert_eq!(
                decode_t32(hw1, hw2),
                DecodedInsn::Undefined { halfword: hw1 },
                "{hw1:04X} {hw2:04X}"
            );
        }
    }

    #[test]
    fn fp_t1_space_never_decodes_as_t0_vfp() {
        // Every T = 1 coprocessor-space prefix × CP10/CP11 × all low-byte
        // and Rt/Vd-nibble extremes: only the single-precision data-
        // processing shape (0xFE, CP10, hw2[4] = 0) decodes, and only to
        // the T = 1 instructions; everything else is Undefined.
        for hw1 in (0xFC00u16..=0xFFFF).filter(|hw1| hw1 & 0xEC00 == 0xEC00) {
            for cp in [0x0A00u16, 0x0B00] {
                for hi in [0x0000u16, 0x7000, 0xF000] {
                    for lo in 0u16..=0xFF {
                        let hw2 = hi | cp | lo;
                        let kind = decode_t32(hw1, hw2).kind();
                        let dp_shape = hw1 & 0x0F00 == 0x0E00 && hw2 & 0x0010 == 0 && cp == 0x0A00;
                        if dp_shape {
                            assert!(
                                matches!(
                                    kind,
                                    InsnKind::VselF32
                                        | InsnKind::VmaxnmF32
                                        | InsnKind::VminnmF32
                                        | InsnKind::VrintF32
                                        | InsnKind::VcvtF32ToIntRm
                                        | InsnKind::Undefined
                                ),
                                "{hw1:04X} {hw2:04X} decoded as {kind:?}"
                            );
                        } else {
                            assert_eq!(kind, InsnKind::Undefined, "{hw1:04X} {hw2:04X}");
                        }
                    }
                }
            }
        }
    }

    /// Reference encoder for the round-trip proptest, written from the
    /// ARMv8-M ARM encoding diagrams (independent of `decode_coproc_insn`'s
    /// bit extraction) and anchored by the assembler vectors above.
    fn encode_coproc(insn: &DecodedInsn) -> (u16, u16) {
        let t = |two: bool| if two { 0x1000u16 } else { 0 };
        match *insn {
            DecodedInsn::Mcr {
                two,
                coproc,
                opc1,
                crn,
                rt,
                opc2,
                crm,
            }
            | DecodedInsn::Mrc {
                two,
                coproc,
                opc1,
                crn,
                rt,
                opc2,
                crm,
            } => {
                let l = matches!(insn, DecodedInsn::Mrc { .. }) as u16;
                (
                    0xEE00 | t(two) | (opc1 as u16) << 5 | l << 4 | crn as u16,
                    (rt as u16) << 12
                        | (coproc as u16) << 8
                        | (opc2 as u16) << 5
                        | 0x10
                        | crm as u16,
                )
            }
            DecodedInsn::Mcrr {
                two,
                coproc,
                opc1,
                rt,
                rt2,
                crm,
            }
            | DecodedInsn::Mrrc {
                two,
                coproc,
                opc1,
                rt,
                rt2,
                crm,
            } => {
                let l = matches!(insn, DecodedInsn::Mrrc { .. }) as u16;
                (
                    0xEC40 | t(two) | l << 4 | rt2 as u16,
                    (rt as u16) << 12 | (coproc as u16) << 8 | (opc1 as u16) << 4 | crm as u16,
                )
            }
            DecodedInsn::Cdp {
                two,
                coproc,
                opc1,
                crd,
                crn,
                crm,
                opc2,
            } => (
                0xEE00 | t(two) | (opc1 as u16) << 4 | crn as u16,
                (crd as u16) << 12 | (coproc as u16) << 8 | (opc2 as u16) << 5 | crm as u16,
            ),
            _ => unreachable!("not a coprocessor transfer"),
        }
    }

    fn arb_coproc_insn() -> impl proptest::strategy::Strategy<Value = DecodedInsn> {
        use proptest::prelude::*;
        // Every non-FP coprocessor number (CP10/CP11 belong to the FPU).
        let cp = prop_oneof![0u8..=9, 12u8..=15];
        (
            0u8..5,
            any::<bool>(),
            cp,
            0u8..16,
            0u8..16,
            0u8..16,
            0u8..16,
            0u8..16,
            0u8..8,
        )
            .prop_map(|(sel, two, coproc, a, b, c, d, opc1_4, opc2)| {
                let opc1_3 = opc1_4 & 7;
                match sel {
                    0 => DecodedInsn::Mcr {
                        two,
                        coproc,
                        opc1: opc1_3,
                        crn: a,
                        rt: b,
                        opc2,
                        crm: c,
                    },
                    1 => DecodedInsn::Mrc {
                        two,
                        coproc,
                        opc1: opc1_3,
                        crn: a,
                        rt: b,
                        opc2,
                        crm: c,
                    },
                    2 => DecodedInsn::Mcrr {
                        two,
                        coproc,
                        opc1: opc1_4,
                        rt: a,
                        rt2: b,
                        crm: c,
                    },
                    3 => DecodedInsn::Mrrc {
                        two,
                        coproc,
                        opc1: opc1_4,
                        rt: a,
                        rt2: b,
                        crm: c,
                    },
                    _ => DecodedInsn::Cdp {
                        two,
                        coproc,
                        opc1: opc1_4,
                        crd: d,
                        crn: a,
                        crm: c,
                        opc2,
                    },
                }
            })
    }

    proptest::proptest! {
        /// encode → decode is the identity on every non-FP coprocessor
        /// transfer / CDP (lossless decode, Phase R-4 coproc Step 0).
        #[test]
        fn coproc_decode_round_trips(insn in arb_coproc_insn()) {
            let (hw1, hw2) = encode_coproc(&insn);
            proptest::prop_assert_eq!(decode_t32(hw1, hw2), insn);
        }
    }

    // ----- VFP single-precision split-bit register-number boundaries ------
    //
    // S0/S15/S16/S31 exercise the V-field + high-bit reconstruction; a naive
    // contiguous extraction aliases S16-S31. VMOV Sn<->Rt is the cleanest
    // probe because Sn is built from Vn (hw1[3:0]) + N (hw2[7]).

    #[test]
    fn vfp_vmov_register_split_bits_s0() {
        // S0: Vn=0, N=0. VMOV S0, R0.
        // hw1=0xEE00, hw2: Rt=0, coproc=1010, N=0, bit4=1 → 0x0A10.
        let insn = decode_t32(0xEE00, 0x0A10);
        assert_eq!(
            insn,
            DecodedInsn::VmovSingleReg {
                to_arm: false,
                sn: 0,
                rt: 0,
            }
        );
    }

    #[test]
    fn vfp_vmov_register_split_bits_s15() {
        // S15: Vn=7 (hw1[3:0]), N=1 (hw2[7]). Sn = (7<<1)|1 = 15.
        // hw1=0xEE07, hw2: Rt=5, coproc=1010, N=1, bit4=1 → 0x5A90.
        let insn = decode_t32(0xEE07, 0x5A90);
        assert_eq!(
            insn,
            DecodedInsn::VmovSingleReg {
                to_arm: false,
                sn: 15,
                rt: 5,
            }
        );
    }

    #[test]
    fn vfp_vmov_register_split_bits_s16() {
        // S16: Vn=8, N=0. Sn = (8<<1)|0 = 16 (first register that needs the
        // high-bit path; a contiguous 5-bit extraction would yield 8).
        // hw1=0xEE08, hw2: Rt=6, coproc=1010, N=0, bit4=1 → 0x6A10.
        let insn = decode_t32(0xEE08, 0x6A10);
        assert_eq!(
            insn,
            DecodedInsn::VmovSingleReg {
                to_arm: false,
                sn: 16,
                rt: 6,
            }
        );
    }

    #[test]
    fn vfp_vmov_register_split_bits_s31() {
        // S31: Vn=15, N=1. Sn = (15<<1)|1 = 31.
        // hw1=0xEE0F, hw2: Rt=7, coproc=1010, N=1, bit4=1 → 0x7A90.
        let insn = decode_t32(0xEE0F, 0x7A90);
        assert_eq!(
            insn,
            DecodedInsn::VmovSingleReg {
                to_arm: false,
                sn: 31,
                rt: 7,
            }
        );
    }

    #[test]
    fn vfp_vadd_split_bits_high_registers() {
        // VADD.F32 S31, S30, S29 — exercises Sd/Sn/Sm high-bit assembly all
        // at once. Sd=(Vd<<1)|D, Sn=(Vn<<1)|N, Sm=(Vm<<1)|M.
        //   Sd=31 → Vd=15, D=1
        //   Sn=30 → Vn=15, N=0
        //   Sm=29 → Vm=14, M=1
        // hw1: 1110_1110_0(D=1)11_(Vn=1111) = 1110_1110_0111_1111 = 0xEE7F
        // hw2: (Vd=1111)(coproc=1010)(N=0)(0)(M=1)(0)(Vm=1110)
        //      = 1111_1010_0010_1110 = 0xFA2E
        let insn = decode_t32(0xEE7F, 0xFA2E);
        assert_eq!(
            insn,
            DecodedInsn::VaddF32 {
                sd: 31,
                sn: 30,
                sm: 29,
            }
        );
    }

    // ----- F2: VSUB/VMUL/VDIV/VMOV-imm decode --------------------------------
    //
    // All three-register arithmetic ops share VADD's shape; only the
    // {23,21,20}/op6 opcode select differs. These tests pin each opcode to its
    // own variant and prove they are not confused with one another or VADD.

    #[test]
    fn coproc_cp10_vsub_decodes_as_vsub_f32() {
        // VSUB.F32 S0,S0,S0 — same {23,21,20}=011 as VADD but op6(hw2[6])=1.
        // hw1=0xEE30, hw2=0x0A40 (coproc=1010, op6=1).
        let insn = decode_t32(0xEE30, 0x0A40);
        assert_eq!(
            insn,
            DecodedInsn::VsubF32 {
                sd: 0,
                sn: 0,
                sm: 0,
            }
        );
        // The op6=0 sibling at the same opcode is still VADD, not VSUB.
        assert_eq!(
            decode_t32(0xEE30, 0x0A00),
            DecodedInsn::VaddF32 {
                sd: 0,
                sn: 0,
                sm: 0
            }
        );
    }

    #[test]
    fn coproc_cp10_vmul_decodes_as_vmul_f32() {
        // VMUL.F32 S0,S0,S0 — {23,21,20}=010 (hw1[5] set only), op6=0.
        // hw1=0xEE20, hw2=0x0A00.
        let insn = decode_t32(0xEE20, 0x0A00);
        assert_eq!(
            insn,
            DecodedInsn::VmulF32 {
                sd: 0,
                sn: 0,
                sm: 0,
            }
        );
        // op6=1 at the same opcode is VNMUL (decoded separately in F5);
        // crucially it must NOT mis-decode as VMUL.
        assert!(!matches!(
            decode_t32(0xEE20, 0x0A40),
            DecodedInsn::VmulF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE20, 0x0A40),
            DecodedInsn::VnmulF32 { .. }
        ));
    }

    #[test]
    fn coproc_cp10_vdiv_decodes_as_vdiv_f32() {
        // VDIV.F32 S0,S0,S0 — {23,21,20}=100 (hw1[7] set only), op6=0.
        // hw1=0xEE80, hw2=0x0A00.
        let insn = decode_t32(0xEE80, 0x0A00);
        assert_eq!(
            insn,
            DecodedInsn::VdivF32 {
                sd: 0,
                sn: 0,
                sm: 0,
            }
        );
        // op6=1 at the VDIV opcode is UNDEFINED in the arch — not decoded
        // as VDIV.
        assert!(!matches!(
            decode_t32(0xEE80, 0x0A40),
            DecodedInsn::VdivF32 { .. }
        ));
    }

    #[test]
    fn vfp_arith_opcodes_are_not_confused() {
        // The four opcode selects must each land on their own variant.
        assert!(matches!(
            decode_t32(0xEE30, 0x0A00),
            DecodedInsn::VaddF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE30, 0x0A40),
            DecodedInsn::VsubF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE20, 0x0A00),
            DecodedInsn::VmulF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE80, 0x0A00),
            DecodedInsn::VdivF32 { .. }
        ));
    }

    #[test]
    fn vfp_vsub_vmul_vdiv_split_bits_high_registers() {
        // Reuse the VADD high-register encoding (Sd=31, Sn=30, Sm=29 →
        // hw1[3:0]=1111/D=1, Vd=1111, N=0, M=1, Vm=1110) but flip the opcode
        // select per instruction; the split-bit assembly must be identical.
        //   VSUB: hw1=0xEE7F, hw2 = VADD's 0xFA2E with op6=1 → 0xFA6E.
        assert_eq!(
            decode_t32(0xEE7F, 0xFA6E),
            DecodedInsn::VsubF32 {
                sd: 31,
                sn: 30,
                sm: 29
            }
        );
        //   VMUL: opcode {23,21,20}=010 → hw1[5] set, [7]/[4] clear. With
        //   D=1 (hw1[6]) and Vn=1111: hw1 = 1110_1110_0(1)(1)(0)_1111 = 0xEE6F.
        assert_eq!(
            decode_t32(0xEE6F, 0xFA2E),
            DecodedInsn::VmulF32 {
                sd: 31,
                sn: 30,
                sm: 29
            }
        );
        //   VDIV: {23,21,20}=100 → hw1[7] set. D=1, Vn=1111:
        //   hw1 = 1110_1110_1(1)(0)(0)_1111 = 0xEECF.
        assert_eq!(
            decode_t32(0xEECF, 0xFA2E),
            DecodedInsn::VdivF32 {
                sd: 31,
                sn: 30,
                sm: 29
            }
        );
    }

    #[test]
    fn vfp_arith_double_precision_is_undefined() {
        // CP11 (coproc=1011) variants of VSUB/VMUL/VDIV are UNDEFINED on
        // FPv5-SP, exactly like VADD.
        assert_eq!(
            decode_t32(0xEE30, 0x0B40),
            DecodedInsn::Undefined { halfword: 0xEE30 }
        );
        assert_eq!(
            decode_t32(0xEE20, 0x0B00),
            DecodedInsn::Undefined { halfword: 0xEE20 }
        );
        assert_eq!(
            decode_t32(0xEE80, 0x0B00),
            DecodedInsn::Undefined { halfword: 0xEE80 }
        );
    }

    #[test]
    fn vfp_expand_imm32_known_values() {
        // ARM ARM VFPExpandImm reference points.
        assert_eq!(vfp_expand_imm32(0x00), 2.0f32.to_bits()); // 0x4000_0000
        assert_eq!(vfp_expand_imm32(0x70), 1.0f32.to_bits()); // 0x3F80_0000
        assert_eq!(vfp_expand_imm32(0x80), (-2.0f32).to_bits()); // sign bit set
        assert_eq!(vfp_expand_imm32(0xF0), (-1.0f32).to_bits());
    }

    #[test]
    fn coproc_cp10_vmov_immediate_decodes() {
        // VMOV.F32 S0, #2.0 — {23,21,20}=111, op6=0, imm8=0x00.
        // hw1 = 1110_1110_1011_0000 = 0xEEB0 (D=0, imm4H=0).
        // hw2 = Vd=0, coproc=1010, op6=0, imm4L=0 → 0x0A00.
        assert_eq!(
            decode_t32(0xEEB0, 0x0A00),
            DecodedInsn::VmovImmF32 {
                sd: 0,
                imm32: 2.0f32.to_bits(),
            }
        );
        // VMOV.F32 S31, #1.0 — Sd=31 → Vd=1111, D=1; imm8=0x70 → imm4H=7,
        // imm4L=0. hw1 = 1110_1110_1(D=1)(1)(1)_(imm4H=0111) = 0xEEF7.
        // hw2 = (Vd=1111)<<12 | 0x0A00 | imm4L=0 = 0xFA00.
        assert_eq!(
            decode_t32(0xEEF7, 0xFA00),
            DecodedInsn::VmovImmF32 {
                sd: 31,
                imm32: 1.0f32.to_bits(),
            }
        );
    }

    #[test]
    fn vfp_vmov_immediate_op6_set_is_not_immediate() {
        // {23,21,20}=111 with op6=1 is the 2-register "other" group
        // (VABS/VNEG/VMOV-reg/VSQRT/VCMP/VCVT) — it must NOT decode as VMOV
        // immediate.
        assert!(!matches!(
            decode_t32(0xEEB0, 0x0A40),
            DecodedInsn::VmovImmF32 { .. }
        ));
    }

    #[test]
    fn vfp_vmov_immediate_double_precision_is_undefined() {
        // CP11 (coproc=1011) VMOV-imm shape is UNDEFINED on FPv5-SP.
        assert_eq!(
            decode_t32(0xEEB0, 0x0B00),
            DecodedInsn::Undefined { halfword: 0xEEB0 }
        );
    }

    #[test]
    fn vfp_vmov_immediate_fixed_zero_bits_set_is_undefined() {
        // hw2 bits 7 and 5 are fixed-zero in VMOV (immediate). A set bit is
        // UNDEFINED and must NOT decode as VmovImmF32 (else an undefined word
        // would execute as a register write).
        assert_eq!(
            decode_t32(0xEEB0, 0x0A20), // bit5 set
            DecodedInsn::Undefined { halfword: 0xEEB0 }
        );
        assert_eq!(
            decode_t32(0xEEB0, 0x0A80), // bit7 set
            DecodedInsn::Undefined { halfword: 0xEEB0 }
        );
        // Sanity: the clean encoding (bits 7,5 = 0) still decodes VMOV-imm.
        assert!(matches!(
            decode_t32(0xEEB0, 0x0A00),
            DecodedInsn::VmovImmF32 { .. }
        ));
    }

    #[test]
    fn vfp_vldr_positive_and_pc_relative() {
        // VLDR.32 S2, [R3, #20]: P=1,U=1,D=0,W=0,L=1,Rn=3; Vd=1, imm8=5.
        // hw1: 1110_1101_1001_0011 = 0xED93
        // hw2: 0001_1010_0000_0101 = 0x1A05
        let insn = decode_t32(0xED93, 0x1A05);
        assert_eq!(
            insn,
            DecodedInsn::Vldr {
                sd: 2,
                rn: 3,
                imm: 20,
            }
        );

        // VLDR.32 S0, [PC, #-8]: Rn=15, U=0, imm8=2 → -8.
        // hw1: 1110_1101_0001_1111 = 0xED1F (P=1,U=0,D=0,W=0,L=1,Rn=15)
        // hw2: 0000_1010_0000_0010 = 0x0A02
        let lit = decode_t32(0xED1F, 0x0A02);
        assert_eq!(
            lit,
            DecodedInsn::Vldr {
                sd: 0,
                rn: 15,
                imm: -8,
            }
        );
    }

    #[test]
    fn vfp_vmsr_decodes() {
        // VMSR FPSCR, R4: L=0, reg=0001. hw1=0xEEE1, hw2: Rt=4, 0xA10 → 0x4A10.
        let insn = decode_t32(0xEEE1, 0x4A10);
        assert_eq!(insn, DecodedInsn::Vmsr { rt: 4 });
    }

    #[test]
    fn vfp_double_precision_is_undefined() {
        // VADD.F64 (coproc=1011) is not supported by FPv5-SP → Undefined.
        // hw1=0xEE30, hw2 coproc=1011 → 0x0B00.
        assert_eq!(
            decode_t32(0xEE30, 0x0B00),
            DecodedInsn::Undefined { halfword: 0xEE30 }
        );
        // VLDR.64 (coproc=1011) is a plain two-word load on the D16 bank
        // (no double arithmetic involved), so it does decode.
        assert_eq!(
            decode_t32(0xED93, 0x1B05),
            DecodedInsn::Vldr64 {
                dd: 1,
                rn: 3,
                imm: 20,
            }
        );
        // VMRS-shaped encoding with coproc=1011 (double) is UNDEFINED — only
        // coproc=1010 is the real VMRS. hw1=0xEEF1 (L=1, reg=0001),
        // hw2=0x0B10 (Rt=0, coproc=1011, bit4=1). Must NOT decode as Vmrs.
        assert_eq!(
            decode_t32(0xEEF1, 0x0B10),
            DecodedInsn::Undefined { halfword: 0xEEF1 }
        );
        // Sanity: the single-precision form (coproc=1010) still decodes Vmrs.
        assert_eq!(decode_t32(0xEEF1, 0x0A10), DecodedInsn::Vmrs { rt: 0 });
    }

    // ----- F3: VCMP / VCMPE decode --------------------------------------

    #[test]
    fn vfp_vcmp_register_decodes() {
        // VCMP.F32 S0, S1: opc2=0100 (register), E=0.
        // hw1: 1110_1110_1011_0100 = 0xEEB4 (D=0)
        // hw2: Vd=0, 101 sz=0, E=0, bit6=1, M=1, Vm=0 → 0x0A40 | (1<<5) = 0x0A60
        let insn = decode_t32(0xEEB4, 0x0A60);
        assert_eq!(
            insn,
            DecodedInsn::VcmpF32 {
                sd: 0,
                sm: 1,
                with_zero: false,
                signaling: false,
            }
        );
        assert_eq!(insn.kind(), InsnKind::VcmpF32);
    }

    #[test]
    fn vfp_vcmpe_register_decodes() {
        // VCMPE.F32 S2, S3: opc2=0100, E=1 (signaling). Sd=2 → Vd=1,D=0;
        // Sm=3 → Vm=1,M=1.
        // hw1: 0xEEB4; hw2: (1<<12)|0x0A40|(1<<7)|(1<<5)|1 = 0x1AE1
        let insn = decode_t32(0xEEB4, 0x1AE1);
        assert_eq!(
            insn,
            DecodedInsn::VcmpF32 {
                sd: 2,
                sm: 3,
                with_zero: false,
                signaling: true,
            }
        );
    }

    #[test]
    fn vfp_vcmp_with_zero_decodes() {
        // VCMP.F32 S5, #0.0: opc2=0101 (compare with zero), E=0.
        // Sd=5 → Vd=2,D=1. hw1: 0xEEB5 | (1<<6) = 0xEEF5; hw2: (2<<12)|0x0A40.
        let insn = decode_t32(0xEEF5, 0x2A40);
        assert_eq!(
            insn,
            DecodedInsn::VcmpF32 {
                sd: 5,
                sm: 0,
                with_zero: true,
                signaling: false,
            }
        );
    }

    #[test]
    fn vfp_vcmp_with_zero_nonzero_source_field_is_undefined() {
        // VCMP #0.0 has M:Vm SBZ. A nonzero Vm (0x2A41) or M (0x2A60) is a
        // malformed encoding and must decode as Undefined, not VcmpF32.
        assert_eq!(
            decode_t32(0xEEF5, 0x2A41), // Vm=1
            DecodedInsn::Undefined { halfword: 0xEEF5 }
        );
        assert_eq!(
            decode_t32(0xEEF5, 0x2A60), // M=1 (bit5)
            DecodedInsn::Undefined { halfword: 0xEEF5 }
        );
    }

    #[test]
    fn vfp_vcmpe_with_zero_decodes() {
        // VCMPE.F32 S0, #0.0: opc2=0101, E=1.
        // hw1: 0xEEB5; hw2: 0x0A40 | (1<<7) = 0x0AC0.
        let insn = decode_t32(0xEEB5, 0x0AC0);
        assert_eq!(
            insn,
            DecodedInsn::VcmpF32 {
                sd: 0,
                sm: 0,
                with_zero: true,
                signaling: true,
            }
        );
    }

    #[test]
    fn vfp_vcmp_double_precision_is_undefined() {
        // CP11 (coproc=1011) VCMP shape is UNDEFINED on FPv5-SP.
        // hw1: 0xEEB4; hw2 coproc=1011 → 0x0B40.
        assert_eq!(
            decode_t32(0xEEB4, 0x0B40),
            DecodedInsn::Undefined { halfword: 0xEEB4 }
        );
    }

    #[test]
    fn vfp_two_register_group_members_are_not_vcmp() {
        // The copy/unary members of the two-register "other" group (opc2 ∈
        // {0000:VMOV-reg/VABS, 0001:VNEG/VSQRT}) must decode to their own
        // variants, never collide with VcmpF32 (opc2=0100/0101).
        // VABS.F32 S0,S0: opc2=0000, hw2[7:6]=11 → 0xEEB0 / 0x0AC0.
        assert!(!matches!(
            decode_t32(0xEEB0, 0x0AC0),
            DecodedInsn::VcmpF32 { .. }
        ));
        // VNEG.F32 S0,S0: opc2=0001, hw2[7:6]=01 → 0xEEB1 / 0x0A40.
        assert!(!matches!(
            decode_t32(0xEEB1, 0x0A40),
            DecodedInsn::VcmpF32 { .. }
        ));
        // VSQRT.F32 S0,S0: opc2=0001, hw2[7:6]=11 → 0xEEB1 / 0x0AC0.
        assert!(!matches!(
            decode_t32(0xEEB1, 0x0AC0),
            DecodedInsn::VcmpF32 { .. }
        ));
        // opc2=0111 op=1 (VCVT.F64.F32) needs double precision: UNDEFINED.
        assert_eq!(
            decode_t32(0xEEB7, 0x0AC0).kind(),
            InsnKind::Undefined,
            "opc2=0111 (VCVT.F64.F32) is UNDEFINED on FPv5-SP"
        );
    }

    // ----- F4: VCVT integer ↔ float decode ------------------------------
    //
    // Encodings cross-checked against arm-none-eabi-as (-mcpu=cortex-m33
    // -mfpu=fpv5-sp-d16): `vcvt.s32.f32 s0,s0` = EEBD 0AC0, etc.

    #[test]
    fn vfp_vcvt_s32_f32_decodes() {
        // VCVT.S32.F32 S0, S0 (float→signed int, RTZ): opc2=1101, op=1.
        let insn = decode_t32(0xEEBD, 0x0AC0);
        assert_eq!(
            insn,
            DecodedInsn::VcvtF32ToInt {
                sd: 0,
                sm: 0,
                signed: true,
            }
        );
        assert_eq!(insn.kind(), InsnKind::VcvtF32ToInt);
    }

    #[test]
    fn vfp_vcvt_u32_f32_decodes() {
        // VCVT.U32.F32 S0, S0 (float→unsigned int, RTZ): opc2=1100, op=1.
        let insn = decode_t32(0xEEBC, 0x0AC0);
        assert_eq!(
            insn,
            DecodedInsn::VcvtF32ToInt {
                sd: 0,
                sm: 0,
                signed: false,
            }
        );
    }

    #[test]
    fn vfp_vcvt_f32_s32_decodes() {
        // VCVT.F32.S32 S0, S0 (signed int→float): opc2=1000, op=1 (signed).
        let insn = decode_t32(0xEEB8, 0x0AC0);
        assert_eq!(
            insn,
            DecodedInsn::VcvtIntToF32 {
                sd: 0,
                sm: 0,
                signed: true,
            }
        );
        assert_eq!(insn.kind(), InsnKind::VcvtIntToF32);
    }

    #[test]
    fn vfp_vcvt_f32_u32_decodes() {
        // VCVT.F32.U32 S0, S0 (unsigned int→float): opc2=1000, op=0 (unsigned).
        let insn = decode_t32(0xEEB8, 0x0A40);
        assert_eq!(
            insn,
            DecodedInsn::VcvtIntToF32 {
                sd: 0,
                sm: 0,
                signed: false,
            }
        );
    }

    #[test]
    fn vfp_vcvt_split_bit_registers_decode() {
        // VCVT.S32.F32 S1, S2: Sd=1 → Vd=0,D=1 (hw1=0xEEFD); Sm=2 → Vm=1,M=0
        // (hw2=0x0AC1). Confirmed against arm-none-eabi-as (EEFD 0AC1).
        assert_eq!(
            decode_t32(0xEEFD, 0x0AC1),
            DecodedInsn::VcvtF32ToInt {
                sd: 1,
                sm: 2,
                signed: true,
            }
        );
    }

    #[test]
    fn vfp_vcvtr_to_integer_is_not_vcvt() {
        // VCVTR.S32.F32 S0,S0 (FPSCR-rounded, op=0): EEBD 0A40. This is a
        // *distinct* instruction from VCVT (RTZ, op=1), so it must NOT decode
        // as VcvtF32ToInt — it is VcvtF32ToIntRm with FPSCR rounding.
        let insn = decode_t32(0xEEBD, 0x0A40);
        assert!(!matches!(insn, DecodedInsn::VcvtF32ToInt { .. }));
        assert_eq!(
            insn,
            DecodedInsn::VcvtF32ToIntRm {
                sd: 0,
                sm: 0,
                signed: true,
                rmode: FpRounding::Fpscr,
            }
        );
        // Same for the unsigned VCVTR (op=0, opc2=1100): EEBC 0A40.
        assert!(!matches!(
            decode_t32(0xEEBC, 0x0A40),
            DecodedInsn::VcvtF32ToInt { .. }
        ));
    }

    #[test]
    fn vfp_vcvt_double_precision_is_undefined() {
        // CP11 (coproc=1011) VCVT shapes are UNDEFINED on FPv5-SP. The float→
        // int form (opc2=1101, op=1) and the int→float form (opc2=1000) both
        // trap as Undefined rather than silently decoding.
        assert_eq!(
            decode_t32(0xEEBD, 0x0BC0), // VCVT.S32.F32 with CP11
            DecodedInsn::Undefined { halfword: 0xEEBD }
        );
        assert_eq!(
            decode_t32(0xEEB8, 0x0BC0), // VCVT.F32.S32 with CP11
            DecodedInsn::Undefined { halfword: 0xEEB8 }
        );
        // The FPSCR-rounded float→int form (VCVTR, op=0) is
        // `VcvtF32ToIntRm` in single precision, but its CP11 (double) shape
        // must trap as Undefined, consistent with every other CP11 VFP
        // encoding.
        assert_eq!(
            decode_t32(0xEEBD, 0x0B40), // VCVTR.S32.F32 with CP11
            DecodedInsn::Undefined { halfword: 0xEEBD }
        );
        assert_eq!(
            decode_t32(0xEEBC, 0x0B40), // VCVTR.U32.F32 with CP11
            DecodedInsn::Undefined { halfword: 0xEEBC }
        );
    }

    #[test]
    fn vfp_vcvt_is_not_confused_with_vcmp_or_arith() {
        // The two-register group neighbours must not collide with VCVT.
        // VCMP.F32 S0,S1 (opc2=0100) stays VcmpF32, not a VCVT.
        assert!(matches!(
            decode_t32(0xEEB4, 0x0A60),
            DecodedInsn::VcmpF32 { .. }
        ));
        // VADD.F32 S0,S0,S0 (opc≠0x00B0) stays VaddF32.
        assert!(matches!(
            decode_t32(0xEE30, 0x0A00),
            DecodedInsn::VaddF32 { .. }
        ));
        // The float→int VCVT (opc2=1101) is not a VcmpF32.
        assert!(!matches!(
            decode_t32(0xEEBD, 0x0AC0),
            DecodedInsn::VcmpF32 { .. }
        ));
    }

    // ----- VMOV-reg / VABS / VNEG / VSQRT (two-register copy/unary) ------
    //
    // Encodings cross-checked against arm-none-eabi-as (-mcpu=cortex-m33
    // -mfpu=fpv5-sp-d16): `vmov.f32 s0,s1` = EEB0 0A60, `vabs.f32 s0,s1` =
    // EEB0 0AE0, `vneg.f32 s0,s1` = EEB1 0A60, `vsqrt.f32 s0,s1` = EEB1 0AE0.
    // opc2 = hw1[3:0]; op = hw2[7]:
    //   opc2=0000 op=0 → VMOV-reg, op=1 → VABS
    //   opc2=0001 op=0 → VNEG,     op=1 → VSQRT

    #[test]
    fn vfp_vmov_register_decodes() {
        // VMOV.F32 S0, S1: opc2=0000, op=0.
        let insn = decode_t32(0xEEB0, 0x0A60);
        assert_eq!(insn, DecodedInsn::VmovRegF32 { sd: 0, sm: 1 });
        assert_eq!(insn.kind(), InsnKind::VmovRegF32);
        assert_eq!(insn.width(), 4);
    }

    #[test]
    fn vfp_vabs_decodes() {
        // VABS.F32 S0, S1: opc2=0000, op=1.
        let insn = decode_t32(0xEEB0, 0x0AE0);
        assert_eq!(insn, DecodedInsn::VabsF32 { sd: 0, sm: 1 });
        assert_eq!(insn.kind(), InsnKind::VabsF32);
    }

    #[test]
    fn vfp_vneg_decodes() {
        // VNEG.F32 S0, S1: opc2=0001, op=0.
        let insn = decode_t32(0xEEB1, 0x0A60);
        assert_eq!(insn, DecodedInsn::VnegF32 { sd: 0, sm: 1 });
        assert_eq!(insn.kind(), InsnKind::VnegF32);
    }

    #[test]
    fn vfp_vsqrt_decodes() {
        // VSQRT.F32 S0, S1: opc2=0001, op=1.
        let insn = decode_t32(0xEEB1, 0x0AE0);
        assert_eq!(insn, DecodedInsn::VsqrtF32 { sd: 0, sm: 1 });
        assert_eq!(insn.kind(), InsnKind::VsqrtF32);
    }

    #[test]
    fn vfp_two_register_op_bit_is_not_confused() {
        // Within opc2=0000, the op bit (hw2[7]) must split VMOV-reg (op=0)
        // from VABS (op=1) — never swap them.
        assert!(matches!(
            decode_t32(0xEEB0, 0x0A60),
            DecodedInsn::VmovRegF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEEB0, 0x0AE0),
            DecodedInsn::VabsF32 { .. }
        ));
        // Within opc2=0001, op splits VNEG (op=0) from VSQRT (op=1).
        assert!(matches!(
            decode_t32(0xEEB1, 0x0A60),
            DecodedInsn::VnegF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEEB1, 0x0AE0),
            DecodedInsn::VsqrtF32 { .. }
        ));
    }

    #[test]
    fn vfp_two_register_split_bit_registers_decode() {
        // VABS.F32 S17, S16: Sd=17 → Vd=8,D=1 (hw1=0xEEF0); Sm=16 → Vm=8,M=0
        // (hw2=0x8AC8). Confirmed against arm-none-eabi-as (EEF0 8AC8).
        assert_eq!(
            decode_t32(0xEEF0, 0x8AC8),
            DecodedInsn::VabsF32 { sd: 17, sm: 16 }
        );
        // VNEG.F32 S31, S30: EEF1 FA4F (Sd=31 → Vd=15,D=1; Sm=30 → Vm=15,M=0).
        assert_eq!(
            decode_t32(0xEEF1, 0xFA4F),
            DecodedInsn::VnegF32 { sd: 31, sm: 30 }
        );
        // VSQRT.F32 S20, S21: EEB1 AAEA (Sd=20 → Vd=10,D=0; Sm=21 → Vm=10,M=1).
        assert_eq!(
            decode_t32(0xEEB1, 0xAAEA),
            DecodedInsn::VsqrtF32 { sd: 20, sm: 21 }
        );
    }

    #[test]
    fn vfp_two_register_double_precision_is_undefined() {
        // CP11 (coproc=1011) copy/unary shapes are UNDEFINED on FPv5-SP.
        // op is hw2[7]: VMOV.F64 D0,D1 = EEB0 0B41; VABS.F64 = EEB0 0BC1;
        // VNEG.F64 = EEB1 0B41; VSQRT.F64 D0,D1 = EEB1 0BC1.
        assert_eq!(
            decode_t32(0xEEB0, 0x0B41), // VMOV.F64
            DecodedInsn::Undefined { halfword: 0xEEB0 }
        );
        assert_eq!(
            decode_t32(0xEEB0, 0x0BC1), // VABS.F64
            DecodedInsn::Undefined { halfword: 0xEEB0 }
        );
        assert_eq!(
            decode_t32(0xEEB1, 0x0B41), // VNEG.F64
            DecodedInsn::Undefined { halfword: 0xEEB1 }
        );
        assert_eq!(
            decode_t32(0xEEB1, 0x0BC1), // VSQRT.F64
            DecodedInsn::Undefined { halfword: 0xEEB1 }
        );
    }

    #[test]
    fn vfp_two_register_does_not_collide_with_vcvt_or_arith() {
        // The copy/unary group (opc2=0000/0001) must not be confused with
        // VCVT (opc2 ∈ {1000,1100,1101}) or the three-register arith ops.
        assert!(matches!(
            decode_t32(0xEEB1, 0x0AE0), // VSQRT
            DecodedInsn::VsqrtF32 { .. }
        ));
        assert!(!matches!(
            decode_t32(0xEEB1, 0x0AE0),
            DecodedInsn::VcvtF32ToInt { .. } | DecodedInsn::VcvtIntToF32 { .. }
        ));
        // VADD.F32 S0,S0,S0 (opc≠0x00B0) stays VaddF32, not a unary op.
        assert!(matches!(
            decode_t32(0xEE30, 0x0A00),
            DecodedInsn::VaddF32 { .. }
        ));
    }

    // ----- F5: three-register multiply-accumulate group -----------------
    //
    // Every encoding below was cross-checked against arm-none-eabi-as
    // (-mcpu=cortex-m33 -mfpu=fpv5-sp-d16). For S0,S1,S2 the assembler
    // emits:
    //   vmla.f32  s0,s1,s2 = EE00 0A81   vmls.f32  s0,s1,s2 = EE00 0AC1
    //   vnmul.f32 s0,s1,s2 = EE20 0AC1   vnmla.f32 s0,s1,s2 = EE10 0AC1
    //   vnmls.f32 s0,s1,s2 = EE10 0A81
    //   vfma.f32  s0,s1,s2 = EEA0 0A81   vfms.f32  s0,s1,s2 = EEA0 0AC1
    //   vfnma.f32 s0,s1,s2 = EE90 0AC1   vfnms.f32 s0,s1,s2 = EE90 0A81

    #[test]
    fn vfp_vmla_decodes() {
        // Sd=0, Sn=1, Sm=2: D=0/Vd=0, N=1/Vn=0, M=0/Vm=1.
        let insn = decode_t32(0xEE00, 0x0A81);
        assert_eq!(
            insn,
            DecodedInsn::VmlaF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VmlaF32);
        assert_eq!(insn.width(), 4);
    }

    #[test]
    fn vfp_vmls_decodes() {
        let insn = decode_t32(0xEE00, 0x0AC1);
        assert_eq!(
            insn,
            DecodedInsn::VmlsF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VmlsF32);
    }

    #[test]
    fn vfp_vnmul_decodes() {
        let insn = decode_t32(0xEE20, 0x0AC1);
        assert_eq!(
            insn,
            DecodedInsn::VnmulF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VnmulF32);
    }

    #[test]
    fn vfp_vnmla_decodes() {
        let insn = decode_t32(0xEE10, 0x0AC1);
        assert_eq!(
            insn,
            DecodedInsn::VnmlaF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VnmlaF32);
    }

    #[test]
    fn vfp_vnmls_decodes() {
        let insn = decode_t32(0xEE10, 0x0A81);
        assert_eq!(
            insn,
            DecodedInsn::VnmlsF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VnmlsF32);
    }

    #[test]
    fn vfp_vfma_decodes() {
        let insn = decode_t32(0xEEA0, 0x0A81);
        assert_eq!(
            insn,
            DecodedInsn::VfmaF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VfmaF32);
    }

    #[test]
    fn vfp_vfms_decodes() {
        let insn = decode_t32(0xEEA0, 0x0AC1);
        assert_eq!(
            insn,
            DecodedInsn::VfmsF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VfmsF32);
    }

    #[test]
    fn vfp_vfnma_decodes() {
        let insn = decode_t32(0xEE90, 0x0AC1);
        assert_eq!(
            insn,
            DecodedInsn::VfnmaF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VfnmaF32);
    }

    #[test]
    fn vfp_vfnms_decodes() {
        let insn = decode_t32(0xEE90, 0x0A81);
        assert_eq!(
            insn,
            DecodedInsn::VfnmsF32 {
                sd: 0,
                sn: 1,
                sm: 2
            }
        );
        assert_eq!(insn.kind(), InsnKind::VfnmsF32);
    }

    #[test]
    fn vfp_three_reg_arith_opcodes_are_not_confused() {
        // The op6 polarity is OPPOSITE between the MLA/MLS pair and the NMLA/
        // NMLS pair (and likewise FMA/FMS vs FNMA/FNMS). Pin every (opc,op6)
        // cell to catch a copy-paste swap.
        assert!(matches!(
            decode_t32(0xEE00, 0x0A81),
            DecodedInsn::VmlaF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE00, 0x0AC1),
            DecodedInsn::VmlsF32 { .. }
        ));
        // Same opc=0x10 split but op6 flips meaning vs MLA/MLS.
        assert!(matches!(
            decode_t32(0xEE10, 0x0A81),
            DecodedInsn::VnmlsF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE10, 0x0AC1),
            DecodedInsn::VnmlaF32 { .. }
        ));
        // Fused family.
        assert!(matches!(
            decode_t32(0xEEA0, 0x0A81),
            DecodedInsn::VfmaF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEEA0, 0x0AC1),
            DecodedInsn::VfmsF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE90, 0x0A81),
            DecodedInsn::VfnmsF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE90, 0x0AC1),
            DecodedInsn::VfnmaF32 { .. }
        ));
        // Cross-check VNMUL (opc=0x20, op6=1) — siblings of VMUL.
        assert!(matches!(
            decode_t32(0xEE20, 0x0AC1),
            DecodedInsn::VnmulF32 { .. }
        ));
        // And confirm the original ADD/SUB/MUL/DIV slots still resolve.
        assert!(matches!(
            decode_t32(0xEE30, 0x0A81),
            DecodedInsn::VaddF32 { .. }
        ));
        assert!(matches!(
            decode_t32(0xEE20, 0x0A81),
            DecodedInsn::VmulF32 { .. }
        ));
    }

    #[test]
    fn vfp_three_reg_arith_split_bit_high_registers() {
        // vmla.f32 s31,s30,s29 = EE4F FA2E (Sd=31→Vd=15,D=1;
        // Sn=30→Vn=15,N=0; Sm=29→Vm=14,M=1).
        assert_eq!(
            decode_t32(0xEE4F, 0xFA2E),
            DecodedInsn::VmlaF32 {
                sd: 31,
                sn: 30,
                sm: 29,
            }
        );
        // Same Sd/Sn/Sm layout under VFMA (opc=0xA0): EEEF FA2E. Confirms
        // the split-bit assembly is identical across non-fused and fused
        // siblings — only opc/op6 differ.
        assert_eq!(
            decode_t32(0xEEEF, 0xFA2E),
            DecodedInsn::VfmaF32 {
                sd: 31,
                sn: 30,
                sm: 29,
            }
        );
    }

    #[test]
    fn vfp_three_reg_arith_double_precision_is_undefined() {
        // CP11 (coproc=1011, hw2 bits[11:8]=1011) variants of the multiply-
        // accumulate group are UNDEFINED on FPv5-SP, matching the existing
        // policy for VADD/VMUL/VDIV. Spot-check one from each family.
        assert_eq!(
            decode_t32(0xEE00, 0x0B81), // VMLA.F64
            DecodedInsn::Undefined { halfword: 0xEE00 }
        );
        assert_eq!(
            decode_t32(0xEEA0, 0x0B81), // VFMA.F64
            DecodedInsn::Undefined { halfword: 0xEEA0 }
        );
        assert_eq!(
            decode_t32(0xEE10, 0x0BC1), // VNMLA.F64
            DecodedInsn::Undefined { halfword: 0xEE10 }
        );
    }
}
