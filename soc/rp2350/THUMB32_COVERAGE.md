# RP2350 Thumb-2 (32-bit) coverage manifest

Working manifest for closing the **decoder-vs-spec acceptance gap** on the
RP2350 Cortex-M33 Thumb-2 instruction set, and for partitioning the
remaining work safely across parallel agents.

## Status & framing

- **Gate**: `match_word_agrees_with_decoder_on_thumb32` (in
  `cpu/cortex-m/tests/isa_m33/decoder_match_full.rs`, `#[ignore]`, ~100s release) sweeps every
  structurally-valid 32-bit word (6,144 prefixes × 65,536 ≈ 402M) and
  compares the spec matcher against the hand-written decoder.
- This is an **acceptance parity gate against the current decoder**, not
  an ISA-correctness proof. Semantics are checked separately (TOML
  fixtures + axiomatic `Property<S>` specs). See DESIGN.md §13.7.
- **Baseline (2026-06)**: over-claim 0 words (Spec ⊆ Decoder holds);
  decoder-only gap = **25,580,736 words / 23 InsnKind**.
- **Status: S-2 decoder/spec acceptance accounting COMPLETE (2026-06).**
  The hand-maintained per-kind snapshot table is replaced by a derived
  invariant: `classify_gap_word` (core matcher) proves per word that the
  rejection is attributable to a specific spec's operand-domain exclusion
  (NarrowedRegister 11.5M / NarrowedImmediate 0.73M / NarrowedMixed 0.69M),
  and everything else must hit a reasoned `STRUCTURAL_ALLOWLIST` slice
  (bitfield lsb/width edges 1.98M [2b], Clz/Rbit 8,192 HIL-gated) — exact
  counts pinned, unlabeled structural words fail the gate. Semantics
  remain covered by the proptest runner; HIL items are a separate track.
- Follow-ups: ① **resolved 2026-06** (the original note was wrong about
  the root cause). The Mrs (65,408) / Msr (4,000) / Dmb/Dsb/Isb (15
  each) NarrowedImmediate classifications are *not* driven by sysm or
  option being modeled as an operand — those are baked into the base
  on every sysreg/barrier spec. They are *all* attributable to
  **B&lt;cond&gt;.W (T3)**: its mask (`0xD000_F800`) is loose enough to
  also accept those words, and its `cond` operand domain (`0..=13`,
  excluding cond=14 = the AL/B.W T4 alias and cond=15 = the
  secondary-class marker) is the immediate-domain rejection that drives
  the classification. B_COND_W is now annotated with
  `ImmediateRangeNarrowing { operand: "cond" }`, so the
  `annotations_match_spec_constraints` gate covers the cross-check.
  BASEPRI/FAULTMASK executor support landed earlier (541c08e/3ca53d5).
  ② ✅ **resolved 2026-06**: bitfield lsb/width spec widen [2b]
  (−163,744; UBFX/SBFX/BFI/BFC lsb/widthm1/msb domains widened to ARM
  ARM valid ranges, matcher guards reject UNPREDICTABLE lsb+widthm1>31
  and msb<lsb regions).
  ③ ✅ **resolved 2026-06**: barrier option widen [2b]
  (−45, all DMB/DSB/ISB option values 0..=15 modelled as Immediate
  operand; CONSTRAINED UNPREDICTABLE reserved options treated as NOPs
  matching decoder + executor behaviour).
  ④ Clz/Rbit HIL evidence.
  ⑤ ✅ **resolved 2026-06**: MRS/MSR BASEPRI/BASEPRI_MAX/FAULTMASK
  spec authoring [3] (−78; 6 specs added for sysm 17/18/19, MSR
  BASEPRI_MAX implements the strict-stronger commit rule per ARMv8-M
  ARM B5.2.3).
  ⑥ ✅ **resolved 2026-06**: CoprocStub structural slice pinned
  (134,217,728 word allowlist entry — entire CP/FPU encoding space
  collapsed by cc4417e into a single silent NOP stub deferred to
  Phase R-4; sweep gate `match_word_agrees_with_decoder_on_thumb32`
  is now fully green).
- Remaining gap when the derived gate landed: **13,597,511** (was
  14,179,719 before the 2026-06 S-2 restart).
  - −2,058,927: wired S=1 LSR/ASR/ROR shifted-register specs
    (DataProcReg 6,801,267 → 4,742,340).
  - −1,384,448: authored ORN.W/ORNS.W #imm12 specs (byte-rep + rotation,
    S=0/S=1; the only modified-immediate logic op without specs). The
    Imm:Orn structural gap closed; DataProcImm 8,085,504 → 6,701,056.
    `DataProcImm` is now pure high-reg narrowing [2].
  - −159,744: authored LDRB/LDRH/LDRSB/LDRSH_LITERAL_W specs (U=1
    positive-offset PC-relative loads). LoadStoreLiteral 601,088 → 441,344.
  - −216,320: authored the LDRT/STRT family (8 specs, T4 P1U1W0
    unprivileged load/store — see the correction note). Byte ops fully
    covered; word/half keep the aligned-only imm domain pending the widen
    pass. LoadStoreImm 6,132,480 → 5,916,160. Total now **21,761,297**.
  - −2,336,256: widened 15 specs to full raw imm12/imm8 domains (T3
    positive imm12 family: LDR_W/STR_W/LDRH_W/STRH_W/LDRSH_W; T4
    negative imm8 family: LDR_NEG_W/STR_NEG_W/LDRH_NEG_W/STRH_NEG_W/
    LDRSH_NEG_W; LDRT family: LDRT/STRT/LDRHT/STRHT/LDRSHT). Setup uses
    byte-wise writes; MockBus.peek_u16/u32 use peek() byte-slice (no
    alignment check), so store property fns are fine as-is. Over-claim 0.
    LoadStoreImm 5,916,160 → 3,579,904. Total now **19,425,041**.
  - −216,064: widened the literal + pre/post families (LDR_LITERAL_W,
    LDRH/LDRSH_LITERAL_W, and all 20 word/half PRE/POST ± NEG specs) to
    raw imm domains, byte-wise setup writes. Over-claim 0. LoadStoreImm
    3,579,904 → 3,457,024; LoadStoreLiteral 441,344 → 348,160. Total now
    **19,208,977**. (Note: the executing agent's worktree was created
    from a stale base — its isa_spec diff was salvaged via 3-way apply
    and re-verified on main; lesson recorded under Fan-out safety.)
  - −1,094: **register-domain (LR) widen PoC** — added
    `OperandKind::RegisterExcluding { max, excluded_mask }` to core
    (matcher domain check, validator, annotation verifier, proptest
    generator all honour the exclusion; smart-friend-reviewed design)
    and widened SDIV/UDIV Rd/Rn/Rm to the ARM T32 general domain
    `{R0..R12, LR}` (`T32_REG_NO_SP`, SP/PC excluded). Setups/props for
    widened specs must use `reg.read_reg/write_reg` (NOT `reg.r[..]`
    indexing — r14 lives outside the 13-entry array). Sdiv/Udiv 1,899 →
    1,352 each (−547 = 14³−13³, exact). Total now **19,207,883**.
    Next: roll the accessor refactor + `T32_REG_NO_SP` across the
    remaining families (small ops → DataProcReg → DataProcImm →
    LoadStore last, per smart-friend's order); estimated ≈ −4.8M when
    complete.
  - −286,160: **U=0 literal family authored** (LDR/LDRB/LDRH/LDRSB/LDRSH
    _LITERAL_NEG_W; first authoring on the post-refactor infra — family
    module + co-located MatchEntry + 1-line runner tests). Runner geometry:
    setup relocates the instruction to base+0x2000 so negative PC-relative
    offsets stay in-window. imm12 1..8 excluded (architectural self-read of
    the instruction encoding; annotated ImmediateRangeNarrowing, 560 words).
    LoadStoreLiteral 327,680 → 41,520 — residual is fully accounted
    (Rt=SP 40,960 [2a] + the 560 above).
  - −55,272: **S=0 shift-by-32 family authored** ({op}_W_{LSR,ASR}32 ×10
    binary + MVN ×2, imm5=0 baked; single s0_shift32_spec! macro with
    shift-fn + combine-closure params; doubles as executor verification of
    the LSR/ASR #32 data path). DataProcReg 3,347,840 → 3,292,568 — exact
    (10×2×14³ + 2×14²); structural remainder is alias edges only.
  - −16,384: **PLD/PLI Rn widened to SP/LR** (Register{max:14}; Rn=15 is
    the literal form). PreloadHint 155,648 → 139,264.
  - −139,144: **PreloadHint space closed** — PLD/PLI literal (Rn=15, U as
    field), T2 negative-imm8, T1 register form (Rm=PC excluded+annotated),
    plus PRELOAD_RESERVED: a guarded catch-all over the unallocated U=0
    hint residual (guard excludes the real-form hw2 patterns; NOP_RESERVED
    precedent). PreloadHint 139,264 → 120 — fully accounted (Rm=PC 60×2).
  - −85,248: **register-offset load/store widened to the T32 general
    domain** — the 8 REG_W specs dropped their disjoint pseudo-Immediate
    register windows for T32_REG_NO_SP + an alias-aware seeder (Rn==Rm:
    addr = v·(1+2^imm2) with v picked mid-window; effective address taken
    from post-seed register state so aliases stay consistent with the
    pre-state-based props). LoadStoreReg 112,640 → 27,392 — fully
    accounted (SP slots + Rm=PC).
  - −373,248: **small-family LR widen** — rolled `T32_REG_NO_SP` over
    MOVW/MOVT (Rd), ADDW/SUBW (Rd, Rn), BFI (Rd, Rn), BFC (Rd),
    UBFX/SBFX (Rd, Rn); setups/props converted to `read_reg/write_reg`
    (BFI's Rd-then-Rn seed order preserved; MOVT/BFI/BFC pre-Rd reads
    kept on `pre`). MovwImm16/MovtImm16 196,608 → 131,072 each (now pure
    [2a] SP/PC ×imm16); AddwImm/SubwImm 356,352 → 245,760 each (pure
    [2a]); Bfi 463,616 → 456,704; Bfc 30,464 → 30,208; Ubfx/Sbfx
    1,005,312 → 998,400 each (bitfield ops keep an [2b] lsb/width-edge
    slice). Over-claim 0. Total now **18,834,635**.
  - −1,394,500: **DataProcReg shifted-register family LR-domain widen** —
    rolled `T32_REG_NO_SP` over all 22 DataProcReg OPERANDS consts
    (covering the full shifted-register family: LSL/LSR/ASR/ROR #imm5
    variants for ADD/SUB/AND/ORR/EOR/BIC/ORN/ADC/SBC/RSB.W plus their
    S=1 forms ADDS/SUBS/ANDS/ORRS/EORS/BICS/ADCS/SBCS/RSBS.W, MVN/MVNS.W,
    CMP/CMN/TST/TEQ.W shift variants, and LSL/LSR/ASR/ROR_W_IMM plain and
    S=1 forms); all setup/prop fns converted to `read_reg`/`write_reg`;
    `CpuSnapshot::gpr()` extended to also return LR (index 14) so
    `PropertyCheck::RegUnchanged` can verify flag-only ops without
    panicking. DataProcReg 4,742,340 → 3,347,840 (−1,394,500). Over-claim
    0. Total now **17,440,135**.
  - −2,244,608: **DataProcImm modified-immediate family LR-domain widen** —
    rolled `T32_REG_NO_SP` over all 18 DataProcImm OPERANDS consts (28
    individual register-operand slots across MOV_IMM_W / MVN_IMM_W /
    LOGIC_IMM_W / ARITH_IMM_W / ADC_SBC_RSB_IMM_W / COMPARE_IMM_W /
    MOV_MVN_S_IMM_W / LOGIC_S_IMM_W / ARITH_S_IMM_W and their _ROT
    variants); all setup/prop fns converted from `reg.r[..]` indexing to
    `read_reg`/`write_reg` with `u8` register bindings (210 lines changed).
    No splits required — shared OPERANDS consts serve only in-family specs.
    DataProcImm 6,701,056 → 4,456,448 (−2,244,608). Over-claim 0.
    Total now **15,195,527**.
  - −1,015,808: **Thumb-32 load/store family LR-domain widen** — rolled
    `T32_REG_NO_SP` over T3 offset OPERANDS (LDR_W/STR_W/LDRB_W/STRB_W/
    LDRH_W/STRH_W/LDRSB_W/LDRSH_W Rt+Rn), T4 negative OPERANDS
    (LDR_NEG_W/LDRB_NEG_W/LDRH_NEG_W/LDRSB_NEG_W/LDRSH_NEG_W/STR_NEG_W/
    STRB_NEG_W/STRH_NEG_W Rt+Rn), literal OPERANDS (LDR/LDRB/LDRH/LDRSB/
    LDRSH _LITERAL_W Rt only), and LDRT/STRT-family (shares NEG_W OPERANDS,
    so widened automatically); all setup/prop fns converted to
    `read_reg`/`write_reg`. Pre/post writeback WB OPERANDS intentionally
    left with the disjoint-Immediate trick (Rt in 0..=4, Rn in 5..=12) to
    preserve the structural rt≠rn invariant; register-offset OPERANDS
    similarly left with disjoint Immediate ranges. LoadStoreImm
    3,457,024 → 2,461,696; LoadStoreLiteral 348,160 → 327,680
    (−1,015,808). Over-claim 0. Total now **14,179,719**.
  - −163,744: **bitfield lsb/width spec widen [2b]** (S-4 follow-up ②) —
    rolled the operand domains on UBFX/SBFX/BFI/BFC to the full 5-bit
    field range (lsb 0..=31; widthm1 0..=31 for UBFX/SBFX; msb 0..=31 for
    BFI/BFC), and added matcher guards `lsb + widthm1 <= 31` (UBFX/SBFX)
    and `msb >= lsb` (BFI/BFC) so the spec only claims the well-defined
    region. For BFI/BFC the proptest runner can now generate `msb < lsb`
    operand combos (the runner doesn't consult the matcher guard), so a
    new `execute_thumb16_bfi_bfc` adapter tolerates the resulting
    Undefined decode (advances PC by 4 manually) and the prop functions
    early-return Ok for `msb < lsb`. Ubfx/Sbfx 998,400 → 945,088 each
    (NarrowedImmediate/Mixed 196,608 → 0; NarrowedRegister 15,360 →
    31,680; structural 786,432 → 913,408 — the structural slice grew
    because the guard now rejects the lsb+widthm1>31 region that was
    previously NarrowedImmediate); Bfi 456,704 → 403,392; Bfc 30,208 →
    26,400. Over-claim 0. Total now **14,015,975**. The structural
    allowlist slice labels still say "lsb/width edge encodings" but the
    composition is now don't-care-decoder-bits (hw1 `i` + hw2 bit 5) +
    UNPREDICTABLE guard-rejected region; closure of the don't-care
    region is policy kind 2 (HIL-gated, separate track).
  - −45: **barrier option widen [2b]** (S-4 follow-up ③) — added an
    `option` operand field (`Immediate { min: 0, max: 15 }`) at
    bits[19:16] to the shared DSB/DMB/ISB encoding and zeroed the
    option nibble in each spec's `base` (0x8F4F/0x8F5F/0x8F6F_F3BF →
    0x8F40/0x8F50/0x8F60_F3BF). The decoder accepts every option value
    0..15 for each barrier (it discriminates on `hw2 & 0xFFF0` alone);
    the executor treats all three as pure NOPs regardless of option, so
    widening to the full 4-bit domain preserves semantic correctness
    and matches the decoder. Reserved options (DMB/DSB outside
    {2,3,6,7,10,11,14,15}; ISB outside {15}) are CONSTRAINED
    UNPREDICTABLE on real silicon — modelling them as NOPs matches the
    current emulator behaviour and is the conservative
    "act-as-named-equivalent" allowed treatment until Pico 2 HIL
    evidence forces a narrower fidelity decision (manifest policy
    kind 2). Dmb / NarrowedImmediate 15 → 0, Dsb / NarrowedImmediate
    15 → 0, Isb / NarrowedImmediate 15 → 0 (−45). Over-claim 0. Total
    now **14,015,930**.
  - −78: **MRS/MSR BASEPRI/BASEPRI_MAX/FAULTMASK spec authoring [3]**
    (S-4 follow-up ⑤) — added 6 specs for the three remaining ARMv8-M
    Mainline exception-mask sysm values (17 BASEPRI, 18 BASEPRI_MAX,
    19 FAULTMASK). MRS BASEPRI_MAX aliases MRS BASEPRI for reads (ARM
    ARM B5.2.3). MSR BASEPRI clears the lower nibble (`value & 0xF0`,
    RES0 on RP2350). MSR BASEPRI_MAX uses a custom prop mirroring the
    executor's strict-stronger commit rule (commit iff `new_val != 0
    && (cur == 0 || new_val < cur)`); cases=512 so the init_basepri
    sweep covers all three commit/no-commit paths reliably. Net effect:
    decoder accepts 3 sysm × 13 Rd × 2 ops = 78 word newly covered by
    spec. Mrs / NarrowedImmediate 65,408 → 65,360; Msr /
    NarrowedImmediate 4,000 → 3,952. NarrowedRegister ticks +9 each
    (Rd/Rn ∈ {13,14,15} were previously immediate-narrowed via the
    B_COND_W mask path, now they are register-narrowed by the new
    specs' `Register { max: 12 }` domain — same classification policy
    as the other sysreg specs). Over-claim 0. Total now **14,015,852**.
  - **CoprocStub allowlist pin** (S-4 follow-up ⑥): pinned the entire
    coprocessor / FPU / Advanced SIMD encoding space — 134,217,728
    word (2048 hw1 prefixes × 65,536 hw2 values where
    `(hw1 & 0xEC00) == 0xEC00`) — as an explicit STRUCTURAL_ALLOWLIST
    entry. cc4417e collapsed this space into a silent NOP stub because
    the emulator lacks NVIC/UsageFault/FPU/DCP/RCP/GPIOC; real
    Cortex-M33 would raise NOCP UsageFault unless CPACR enables the
    targeted coprocessor. Phase R-4 (extended peripherals) is where
    coproc gets full per-instruction spec coverage; until then the
    pinned count makes any accidental decoder change to this space
    fail the gate. Total decoder-only words unchanged at **14,015,852**
    in the narrowing gap accounting (CoprocStub is structural, not
    narrowing) but the sweep gate
    `match_word_agrees_with_decoder_on_thumb32` is now fully green
    for the first time since cc4417e landed.
  - **Coproc slice split (Phase R-4 coproc Step 0, 2026-09)**: the FPU
    PoC had lifted 2,076,800 CP10 words out of `CoprocStub` into the
    `Vfp*` kinds without an allowlist entry, so the gate was red
    (unlabeled structural 2,076,800; coproc slice drifted to
    129,953,792). Step 0 then decoded the non-FP MCR/MRC/MCRR/MRRC/CDP
    (+`2`) rows losslessly. The single coproc entry is replaced by three
    pinned slices: lossless coproc transfers **33,030,144** ((64 + 512)
    hw1 prefixes × 14 non-FP coprocessor numbers × 4,096), residual
    `CoprocStub` **96,923,648** (LDC/STC, reserved op1 rows,
    unrecognised FP forms) and FPv5-SP `Vfp*` **2,076,800**. No decode
    acceptance changed (the only decode fix — LDC/STC `P=1 U=0 D=1 W=0`
    rows no longer misread as MRRC — stays inside `CoprocStub`). Gate
    green again; per-instruction coproc / VFP specs remain the R-4
    follow-up. (Correction: the three slices sum to 132,030,592, not
    134,217,728 as first written here; the other 2,187,136 words of the
    coproc space already decoded as `Undefined`.)
  - **CP10/CP11 T = 1 fix (R-4 Step 0/1 verify, 2026-09)**: the VFP
    decoder ignored hw1[12], so the 0xFx (T = 1) CP10/CP11 words decoded
    as their T = 0 twins (e.g. `VMAXNM.F32` as `VDIV.F32`, `VSEL` as
    `VADD`/`VMLA`, `VRINTA` as `VCVT`). T = 1 CP10/CP11 now bypasses the
    VFP decoder: the data-processing shape (0xFE prefix, hw2[4] = 0 —
    VSEL/VMAXNM/VMINNM/VRINT/VCVT{A,N,P,M}, valid FPv5 but unimplemented)
    is `CoprocStub`, every other shape (MCR2/MRC2/MCRR2/MRRC2/LDC2/STC2
    p10/p11) is `Undefined`. Slices: lossless **33,030,144** (unchanged),
    `CoprocStub` 96,923,648 → **91,715,584**, `Vfp*` 2,076,800 →
    **1,038,400**; `Undefined` 2,187,136 → 8,433,600. The four sum to
    134,217,728. Over-claim 0, gate green.
  - **GPIOC (Phase R-4 coproc Step 1, 2026-09)**: execute-side only. CP0
    transfers keep decoding as the lossless `Mcr`/`Mrc`/`Mcrr`/`Mrrc`/
    `Cdp` kinds; which CP0 encodings exist (the 55 pico-sdk
    `gpio_coproc.h` forms) is decided by the coprocessor at execute time
    (`cpu::gpioc`), and the rest raise `UndefinedInstruction` there —
    as on silicon, where the core forwards the transfer and the
    coprocessor rejects it. Decoder output and all sweep counts are
    unchanged.
  - **FPv5-SP-D16 completeness (R-4 FPU, 2026-09)**: the libc/libgcc
    decode audit found FP words that were `Undefined` (VLDR/VSTR.64) or
    silent no-ops (VLDM/VSTM/VPUSH/VPOP/FLDMX/FSTMX, 64-bit VMOV,
    fixed-point VCVT, VCVTR, VSEL/VMAXNM/VRINT*/VCVT{A,N,P,M} via
    `FpStub`). The CP10/CP11 decoder is now total (`cpu::fp`): every word
    is a VFP kind or `Undefined`, except VLSTM/VLLDM (131,072 words,
    Secure lazy state, not modelled) which stay on `CoprocStub`; `FpStub`
    is removed. Slices: lossless **33,030,144** (unchanged), `CoprocStub`
    91,715,584 → **84,541,440** (= 1,472 non-FP LDC/STC + reserved-row
    hw1 prefixes × 14 coprocessors × 4,096 + VLSTM/VLLDM), `Vfp*`
    1,038,400 → **1,618,397** (+578,973 in the 12 new kinds, +1,024
    CP11 scalar `VMOV.32 Dd[x]` words that decode as `VmovSingleReg`;
    a nonzero SBZ `hw2[3:0]` is `Undefined`, following the VFP
    fixed-field convention of VCMP #0.0);
    `Undefined` 8,433,600 → 15,027,747 (reserved shapes and every
    double-precision data-processing / D16-D31 form). Sum 134,217,728,
    over-claim 0, gate green.
  - **R-4 residual sweep (2026-09)**: 64-bit `VMOV` with Rt or Rt2 = SP
    (UNPREDICTABLE in T32) now decodes as `Undefined` like the PC case:
    `Vfp*` 1,618,397 → **1,615,718** (−2,679 = (29 write + 28 read
    Rt/Rt2 pairs involving SP) × 47 Dm / Sm:Sm1 operands), `Undefined`
    15,027,747 → 15,030,426. Other slices unchanged, sum 134,217,728.
  - **VLSTM / VLLDM UNDEFINED (R-4 lazy FP, 2026-10)**: ARMv8-M decodes
    them `if !IsSecure() then UNDEFINED`, and with no Security Extension
    modelled the core is never Secure, so the 131,072 VLSTM/VLLDM words
    left the residual stub: `CoprocStub` 84,541,440 → **84,410,368**
    (now non-FP LDC/STC + reserved rows only; slice label drops
    "VLSTM/VLLDM"), `Undefined` 15,030,426 → 15,161,498. No CP10/CP11
    word is on the stub any more. Sum 134,217,728.
  - **Integer ISA completion (Phase R-4, 2026-09)**: the decoder gained
    the ARMv8-M Mainline integer groups gcc emits (`cpu/decode_int.rs`):
    register shifts, (accumulating) extends, REV.W family, MUL/MLA/MLS,
    long multiplies (incl. UMAAL), LDM/STM.W (PUSH.W/POP.W), LDRD/STRD,
    exclusives + acquire/release, TBB/TBH, TT, 32-bit hints, SG, SSAT/USAT,
    RRX and LDR.W with Rt = PC. These decoders enforce every
    should-be-one / should-be-zero bit and refuse UNPREDICTABLE register
    choices and `BitCount(registers) < 2` LDM/STM lists (see the
    "R-4 integer families" note in the permissiveness policy below), so
    they accept canonical encodings only. None has an isa_spec yet, so
    each family is pinned by a "decode-only, spec pending (R-4)"
    STRUCTURAL_ALLOWLIST slice that a faithful spec can retire in full:
    reg shift/extend/REV.W **69,580**, MUL/MLA/MLS + long multiply
    **257,936**, LDM/STM.W **1,890,548**, LDRD/STRD + literal
    **8,042,496**, exclusives + acquire/release **721,098**, TBB/TBH + TT
    **1,260**, SSAT/USAT **790,272**, SG **1**. RRX (DataProcReg,
    **81,920** words), LDR.W PC (LoadStoreImm **80,640** / LoadStoreReg
    **960** / LoadStoreLiteral **8,192**; LDRT PC is refused), CLREX
    (**1**) and the F3AF hints (**256**) are accepted by an existing
    spec's operand mask and so classify as Narrowed*. That label only
    means "an existing spec's mask covers the word": the spec does not
    model RRX or the interworking branch, so these words need a
    semantic spec extension (not just a domain widen) to retire.
    Decoder-only total **144,568,785** after merging with the FPv5-SP-D16 completeness change (151,162,932 on the integer branch alone), Narrowed* sum **11,365,101**,
    over-claim 0, gate green. The single-instruction
    fixtures for these families live in `cpu/cortex-m/tests/fixtures/cpu_spec_pending/`
    (checked by `toml_spec_coverage.rs` to decode and to have no spec;
    promote them to `cpu/cortex-m/tests/fixtures/cpu/` when a spec lands).
  - **DSP extension (Phase R-4, 2026-09)**: `cpu/dsp.rs` decodes and
    executes every Thumb-32 DSP instruction (parallel add/subtract x36,
    QADD/QSUB/QDADD/QDSUB, SSAT16/USAT16, SEL, USAD8/USADA8, PKHBT/PKHTB,
    SXT(A)B16/UXT(A)B16, SMUL/SMLA<x><y>, SMULW/SMLAW<y>, SMLAL<x><y>,
    SMUAD/SMUSD/SMLAD/SMLSD{X}, SMLALD/SMLSLD{X}, SMMUL/SMMLA/SMMLS{R})
    as `DecodedInsn::Dsp`. Same contract as the integer families: SP/PC
    operands, Ra = SP, RdLo == RdHi, SMMLS Ra = PC, unallocated rows and
    SBZ violations (SSAT16/USAT16 hw1[10]/hw2[5:4], XTB16 hw2[6], PKH
    S/hw2[4]) stay `Undefined`, so the slices hold canonical encodings
    only. Pinned slices (each equals the analytic count with 14 register
    choices R0-R12/LR): parallel add/subtract **98,784** (36 x 14^3),
    QADD family + SSAT16/USAT16 **17,248**, SEL/USAD8/USADA8 **43,904**,
    PKH + XTB16 family **199,136**, halfword/word multiplies incl.
    SMLAL<x><y> **389,648**, dual multiplies **307,328**, SMMUL family
    **159,152** (DSP total 1,215,200). MSR now decodes the mask field:
    `APSR_g` / `APSR_nzcvqg` (mask 01/11, SYSm 0..=3) are accepted
    (Narrowed* via B<cond>.W's loose mask: Msr NarrowedImmediate 3,570 /
    NarrowedRegister 9), mask = 00, mask != 10 on non-APSR SYSm, and
    `Rn` = SP/PC (UNPREDICTABLE for every MSR form; previously accepted
    for mask = 10, -528 words) stay `Undefined`; the executor writes
    NZCVQ and GE per mask (previously `MSR APSR_nzcvq` clobbered GE, and
    the `MSR_APSR` / `MSR_XPSR` specs encoded that bug — fixed to "GE
    preserved"). Decoder-only total **145,780,906**, Narrowed* sum
    **11,364,701**, over-claim 0, gate green. Semantics: proptests vs an
    independent ARM-ARM-pseudocode model (`cpu/cortex-m/tests/dsp_isa.rs`,
    `cpu/cortex-m/tests/support/dsp_ref.rs`), `cpu_spec_pending/dsp_32.toml`, and the
    gcc `arm_acle.h` E2E `tests/dsp_e2e.rs`.

## Decoder permissiveness policy (revised 2026-06)

Guiding criterion (user decision): a behaviour change to the decoder is
acceptable **only if it makes the emulator more faithful to real
hardware** — ARM-ARM aesthetics alone do not justify it. That splits the
"decoder accepts something odd" cases into three distinct kinds:

1. **"SEE <other-instruction>"** — the bit pattern IS another real
   instruction (not UNDEFINED). The faithful treatment is to decode it as
   that instruction. If the current generic decode already has identical
   semantics under the present machine model, keep it and close the gap by
   *authoring specs*; no decoder change. (Case in point: LoadStore T4
   `P1U1W0` — see correction below.)
2. **CONSTRAINED UNPREDICTABLE** (e.g. reserved-copy mismatch) — real
   hardware may do any behaviour from the permitted set (UNDEFINED, NOP,
   execute-ignoring-field, ...). Without real-RP2350 evidence, *neither*
   narrowing nor keeping permissive can claim superior fidelity, so
   **hold the current behaviour** (no unverifiable change), annotate the
   gap (`DecoderPermissive`), and settle it later with HIL measurement on
   a Pico 2.
3. **Genuinely UNDEFINED / unallocated** — faithful hardware raises
   UsageFault; the decoder should return `Undefined`. Narrowing here is a
   fidelity *improvement* and needs no hardware evidence (e.g. the AVR
   reserved-bit narrowing 6e0a907, `P0W0`, writeback `rt==rn` rejection).

Decoder public-contract changes remain human-reviewed; agents only do the
post-decision mechanical work.

**R-4 integer families (2026-09).** Every word the R-4 integer decoders
(`cpu/decode_int.rs`, CLREX, the F3AF hints; and the DSP decoders in
`cpu/dsp.rs`) accept was `Undefined` before R-4. A word that violates a should-be-one / should-be-zero bit of
these encodings (LDREX-family hw2[11:8]/hw2[3:0], TBB/TBH hw2[15:8],
TT hw2[5:0], extend hw2[6], SSAT/USAT hw1[10]/hw2[5], hint hw2[13]/[11],
CLREX hw2[3:0], REV.W Rm copies) or is UNPREDICTABLE by register choice
or list size is kind 2 or 3 above; for kind 2 "hold the current
behaviour" means *stay `Undefined`*, so the decoder enforces them (an
earlier draft ignored SBO/SBZ bits, which put ~4.8M non-canonical words in
the allowlist slices; objdump flags them `<UNDEFINED>`). The slices
therefore hold canonical encodings only. Flagged for human sign-off
together with the R-4 decoder contract change.

Immediate **under-modelling** (e.g. `LDR_W` modelling only word-aligned
imm12): the encoding is ISA-valid, but — **correction (2026-06)** — this
is *not* a spec-only fix. The executor passes the raw address to the bus
(`execute_load_store_at` → `bus.read32/16`), and `MockBus` (core) rejects
unaligned word/half accesses with `BusError::Alignment`; the RP2350
SystemBus doesn't exist yet (R-2). Real M33 *supports* unaligned
LDR/LDRH/STR/STRH to normal memory (CCR.UNALIGN_TRP=0 default), so the
emulator currently diverges from real hardware here — a genuine [2b]
deferred-valid gap, blocked on **unaligned-access support in the bus
layer**. Widening the spec first would just make the runner's setup
panic. The bus contract change (MockBus + the eventual SoC buses; affects
all ISAs' test infra) is a human-reviewed design call.

### Correction (2026-06): T4 P1U1W0 is the LDRT family, not "SEE T3"

An earlier revision of this file (and commit 0312c3c's message) claimed
LoadStore T4 `P=1,U=1,W=0` was "SEE LDR(imm) T3" i.e. UNDEFINED-ish and a
decoder-narrow candidate. **That was wrong.** Per ARMv7-M A7.7.66 /
ARMv8-M Mainline, that bit pattern is the *unprivileged* load/store
family: LDRT/STRT/LDRBT/STRBT/LDRHT/STRHT/LDRSBT/LDRSHT (LDRT T1 =
`1111 1000 0101 Rn | Rt 1110 imm8`, hw2[11:8] = 1:P:U:W = 1110). All 8
ops have T-variants — matching the measured 8 × 43,264 exactly. Real
M33 silicon executes them; with the current privileged-only, MPU-less
machine model their semantics are identical to the plain offset form, so
the decoder's current `LoadStoreImm{index,!wback}` decode is *faithful*.
Closure = author LDRT-family specs (kind 1 above). When privilege/MPU
modelling lands (Phase R-5), revisit with a distinct decode variant.

Decision state under this policy:
- **LoadStore T4 P1U1W0** → author LDRT-family specs (clean authoring,
  ~346K; no decoder change).
- **CLZ/RBIT `hw2[3:0] != Rm`** → kind 2: hold current permissive decode,
  annotate, revisit with Pico 2 HIL evidence.
- **Spec-widen** (`LDR_W`/`STR_W`/`LDRH_W`/`STRH_W`/`LDRSH_W` imm12 →
  full 12-bit; `_NEG_W`/LDRT-family imm8 analogues) → **blocked on
  unaligned-access support in the bus layer** (see the correction above);
  needs a green light on the MockBus/BusAccessor contract change first.

## Closure categories

- **[1]** fully unspecced opcode (no spec const) — write the spec.
- **[2]** operand-domain narrowing on an already-specced insn:
  - **[2a]** permanent: excluded encodings are ISA-UNPREDICTABLE
    (Rd/Rn/Rm = PC/SP). Keep & annotate with `CoverageGapReason`.
  - **[2b]** deferred-valid: excluded encodings are ISA-*valid* but not
    modelled yet (LR=14, barrier option, BASEPRI/FAULTMASK). Widen the
    spec later; do **not** freeze as permanent.
- **[3]** structural: the decoder accepts an encoding no spec models
  (missing sub-op / shift form). Write specs.

## Workflow: authoring a spec after the 2026-06 infra refactor

Where things live now (S-A/S-D refactor):

- Specs live in **family modules** under `cpu/cortex-m/tests/isa_m33/isa_spec/` (e.g.
  `thumb32_dataproc_imm.rs`); `mod.rs` holds shared scaffolding
  (`FLAG_*`, `T32_REG_NO_SP`, branch/LR/SP prop helpers, reg2/reg3
  consts, `execute_thumb16`) reachable via `use super::*`.
- Matcher wiring is **co-located**: each family ends with a
  `pub const <FAMILY>_MATCH_ENTRIES: &[MatchEntry<CpuState>]`;
  `mod.rs` aggregates them as `RP2350_MATCH_ENTRY_FAMILIES`.
- Runner tests are macro-generated: one line per spec in
  `cpu/cortex-m/tests/isa_m33/isa_spec_runner.rs`'s `spec_runner_tests!` list.

New-spec checklist (everything lands in two files):

1. Add the spec const (+ setup/props) to its family module.
2. Add `match_entry(&NEW_SPEC)` (or `_with_guard`/`_annotated`) to the
   **same file's** `*_MATCH_ENTRIES` — wiring is visible in the same diff.
3. Add one line to `spec_runner_tests! { new_spec: NEW_SPEC, cases: 512; }`
   (store specs: `, bus: NEW_SPEC_BUS_PROPERTIES`).
4. Gates: `cargo test -p mimop-cortex-m --test isa_m33` (validate + runner + Thumb-16
   sweep + non-ambiguity), then the Thumb-32 sweep:
   `cargo test -p mimop-cortex-m --release --test isa_m33 -- --ignored`

Snapshot update recipe: when a gap closes, the sweep fails and prints a
per-kind delta plus a **paste-ready actual table** — copy the rows into
the `expected` table and re-attach the per-row `[1]/[2]/[3]` closure
comments (Thumb-16: the reason fns). Record the delta in this manifest's
Progress list.

## Fan-out safety

The matcher's global non-ambiguity (`validate_match_set`) is only sound on
the **final combined** spec set; a git worktree per agent removes *textual*
conflicts but not this semantic one. Safe recipe:

1. Partition fan-out **by selector** (disjoint `hw1` opcode regions — see
   inventory). Cross-agent ambiguity is then structurally near-impossible.
2. Never split one selector's sub-ops across agents (they share `hw1` and
   differ only in `hw2`/op bits — mutually ambiguous). One selector = one
   agent/worktree; that agent owns guard-shape consistency.
3. After merge, run a **combined** `validate_match_set` + the 32-bit sweep
   once; confirm the per-selector count dropped and ambiguity stayed 0.
4. **Verify the agent's base first** (2026-06 lesson): one agent worktree
   was created from a 15-commit-stale base — it "re-implemented" executor
   code main already had and tested against old spec sets. Instruct
   agents to run `git log --oneline -1` and confirm the expected HEAD
   before working; integrators must check `git merge-base` before
   merging, and salvage via file-scoped `git apply -3` if stale.

## Selector inventory (decoder entry points, disjoint hw1 regions)

| Selector kind | decoder fn (`cpu/decode.rs`) | hw1 discriminant | gap |
|---|---|---|---|
| DataProcImm | `decode_data_proc_modified_imm` | `op1==10, hw1[9]=0, hw2[15]=0` | 8,085,504 |
| DataProcReg | `decode_data_proc_shifted_reg` | `hw1[15:9]=1110101, hw2[15]=0` | 6,801,267 |
| LoadStoreImm/Reg/Literal | `decode_load_store_single` | `hw1[15:9]=1111100` | 6,132,480 / 112,640 / 601,088 |
| Clz/Rbit | `decode_data_proc_reg_misc` | `hw1[15:8]=11111010, hw1[7]=1, hw2[15:12]=1111` | 4,096 / 4,096 |
| Sdiv/Udiv | inline (`hw1 & 0xFFD0 == 0xFB90`) | divide group | 1,899 / 1,899 |
| Mrs/Msr, Movw/Movt, Addw/Subw, Bfi/Bfc/Ubfx/Sbfx, PreloadHint | various | — | see snapshot |

## op4 → op alias map (DataProcImm & DataProcReg share this)

`data_proc_op_from_op4(op4, S, Rn, Rd)`:

| op4 | op | alias |
|---|---|---|
| 0000 | AND | → TST if Rd=15 & S |
| 0001 | BIC | |
| 0010 | ORR | → MOV if Rn=15 |
| 0011 | ORN | → MVN if Rn=15 |
| 0100 | EOR | → TEQ if Rd=15 & S |
| 1000 | ADD | → CMN if Rd=15 & S |
| 1010 | ADC | |
| 1011 | SBC | |
| 1101 | SUB | → CMP if Rd=15 & S |
| 1110 | RSB | |
| others | — | Undefined |

## DataProcReg + DataProcImm decomposition (measured)

`thumb32_dataproc_gap_breakdown` (diagnostic, `#[ignore]`) buckets the gap
by `DataProcOp` and by whether a **non-baked** register (excluding the
alias-baked PC) reaches 13/14/15:

```
TOTAL 14,886,771 gap
  ├─ 11,352,812 (76%)  touch a non-baked high reg → [2] register narrowing
  └─  3,533,959 (24%)  all-low-reg → [3] structural
        ├─ Imm:Orn      1,384,448   ← no ORN_IMM_W spec exists (clean [3])
        ├─ Reg binary ×11  ~213,109/op ≈ 2,058,927  ← shifted-register form;
        │                                              root cause found =
        │                                              97 configs/op:
        │                                                S=1 LSR/ASR #1..32,
        │                                                S=1 ROR #1..31 (95),
        │                                                S=0 LSR/ASR #32 (2).
        │                                              ✅ CLOSED the S=1 part
        │                                              (95/97) by wiring
        │                                              already-defined
        │                                              {op}S_W_{LSR,ASR,ROR}
        │                                              specs (33 specs, were
        │                                              proptest-verified but
        │                                              unwired). −2,058,927.
        │                                              Remaining: S=0 LSR/ASR
        │                                              #32 (imm5=0 ⇒ shift-32
        │                                              special encoding).
        └─ residual (Reg:Mvn 16,393; Reg:Mov 676; alias Cmn/Cmp/Teq/Tst 338 ea)
```

`thumb32_dataproc_reg_shift_gap` (diagnostic) pinned the per-op gap to
exactly 97 `(S, shift_type, amount)` configs × 13³ low-reg combos.

**Implication**: the bulk of these two big selectors is [2] narrowing
(annotate, do not write specs). The genuine [3] spec-writing is small and
specific:

1. ✅ **ORN immediate** — authored `ORN_IMM_W` / `ORN_IMM_W_ROT` /
   `ORNS_IMM_W` / `ORNS_IMM_W_ROT` (mirrors BIC; `logic_s_imm_w_compute`
   extended with op_kind 4 = `Rn | !value`). Proptest-verified (8 runner
   tests) + wired into the matcher. Closed 1,384,448.
2. ✅ **Shared shifted-register structural gap** — root-caused to 97
   `(S,type,amount)` configs/op; closed the 95-config S=1 part by wiring
   the already-defined specs. −2,058,927. Remainder: S=0 LSR/ASR #32.

## DataProcImm ops with **zero** gap (fully spec-covered)

And, Add, Adc, Bic, Cmn, Cmp, Eor — every decoder-accepted modified-imm
word for these ops is matched by a spec (their `*_IMM_W` / `*_IMM_W_ROT`
families cover the full register + imm12 domain). Mov/Mvn/Orr/Rsb/Sbc/Sub/
Teq/Tst gaps are pure [2] narrowing (struct=0); Orn is the only [3].

## LoadStore* decomposition (measured)

`thumb32_loadstore_gap_breakdown` (diagnostic) buckets the 6,846,208-word
LoadStore gap (Imm 6,132,480 + Reg 112,640 + Lit 601,088) by op +
addressing mode + high-reg:

```
TOTAL 6,846,208
  ├─ 2,633,568 (38%)  high-reg → [2] narrowing
  └─ 4,212,640 (62%)  structural [3], concentrated in:
        ├─ Imm idx=1 wb=0 (plain offset form): Ldr/Str ~595k, Ldrh/Ldrsh
        │    ~411k, Ldrb/Ldrsb ~43k each — the bulk of the structural gap
        ├─ Lit (PC-relative literal): LDR/LDRB/LDRH/LDRSB/LDRSH_LITERAL_W
        │    now wired (U=1 form). Remaining ~106k each = U=0 form + Rt=15
        │    (PreloadHint) variants not yet modelled
        └─ Imm idx=0 wb=1 (post-index) & idx=1 wb=1 (pre-index): ~60–75k
             per op — pre/post forms (LDR_PRE_W/POST_W etc. exist & are
             wired, so this residual is a narrower sub-region — needs a
             follow-up bisect to see what's left)
```

Unlike DataProc, LoadStore is **majority structural** (62%).

### Imm idx=1/wb=0 offset-form bisect (measured)

`thumb32_loadstore_offset_bisect` splits the 2,552,576-word offset gap
(all-low-reg) by raw encoding form. **Key finding: the remainder is NOT
clean missing-instruction authoring — it is two design calls:**

```
T3 imm12 (+):  Ldr/Str 519,168, Ldrh/Ldrsh/Strh 346,112, Ldrb/Strb/Ldrsb 0
T4 P1U1W0  :   every op 43,264 (= 256 imm8 × 13² low-reg)   → 346,112 total
T4 P1U0W0  :   Ldr/Str 32,448, Ldrh/Ldrsh 21,632 (neg offset residual)
```

- **T3 unaligned-immediate under-modelling [2b/3].** `LDR_W` & friends
  model imm12 with a *10-bit* field (`Immediate{0..1023}` at word bits
  [27:18]) — i.e. only **word-aligned** offsets (low 2 imm bits forced 0);
  halfword specs model only halfword-aligned. The gap is the unaligned
  byte offsets (`LDRB_W`/`STRB_W` model full 12-bit → zero gap, confirming
  this). LDR.W *does* allow any byte offset, so the fix is to **widen the
  spec's imm field to full 12-bit** (executor is byte-addressed). Touches
  existing working specs — verify via the runner.
- **T4 P1U1W0 is the LDRT family — CORRECTED.** (The original bullet here
  mis-read it as "SEE T3"/UNDEFINED and proposed decoder narrowing; see
  the policy section's correction note.) These are the real unprivileged
  load/stores LDRT/STRT/…/LDRSHT; the current decode is faithful under
  the privileged-only model. Closure = **author the 8 LDRT-family specs**
  (mirror the `_NEG_W` family shape with the `P1U1W0` base, positive
  imm8). Clean fan-out-able authoring after all.
- **T4 P1U0W0 (negative offset)** residual: `LDR_NEG_W` likewise models an
  aligned imm8 subset; same widen-the-imm-domain question as T3.

So the remaining LoadStore offset gap = LDRT-family authoring (clean) +
the spec-widen of the aligned-only imm domains (no behaviour change).

## TODO (other selectors)

- R-4 integer families (LDM/STM.W, LDRD/STRD, exclusives, multiplies,
  reg shift/extend, TBB/TBH/TT, SSAT/USAT, SG) and the DSP extension
  (7 `dsp:` slices): author specs and retire the "decode-only, spec
  pending (R-4)" slices.
- PreloadHint (155,648): PLD/PLI variants beyond PLD_IMM/PLI_IMM.
- Mrs/Msr SYSm: bisect [2a]/[2b]. (Movw/Movt/Addw/Subw + bitfield-op LR
  slices widened; bitfield lsb/width edges remain [2b].)
- Clz/Rbit: CONSTRAINED UNPREDICTABLE reserved-copy mismatch — on hold
  pending Pico 2 HIL evidence (see policy kind 2); keep permissive +
  annotate for now.
