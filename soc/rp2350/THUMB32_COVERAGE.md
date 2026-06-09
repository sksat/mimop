# RP2350 Thumb-2 (32-bit) coverage manifest

Working manifest for closing the **decoder-vs-spec acceptance gap** on the
RP2350 Cortex-M33 Thumb-2 instruction set, and for partitioning the
remaining work safely across parallel agents.

## Status & framing

- **Gate**: `match_word_agrees_with_decoder_on_thumb32` (in
  `tests/decoder_match_full.rs`, `#[ignore]`, ~100s release) sweeps every
  structurally-valid 32-bit word (6,144 prefixes × 65,536 ≈ 402M) and
  compares the spec matcher against the hand-written decoder.
- This is an **acceptance parity gate against the current decoder**, not
  an ISA-correctness proof. Semantics are checked separately (TOML
  fixtures + axiomatic `Property<S>` specs). See DESIGN.md §13.7.
- **Baseline (2026-06)**: over-claim 0 words (Spec ⊆ Decoder holds);
  decoder-only gap = **25,580,736 words / 23 InsnKind**.
- **Progress**: **21,977,617**.
  - −2,058,927: wired S=1 LSR/ASR/ROR shifted-register specs
    (DataProcReg 6,801,267 → 4,742,340).
  - −1,384,448: authored ORN.W/ORNS.W #imm12 specs (byte-rep + rotation,
    S=0/S=1; the only modified-immediate logic op without specs). The
    Imm:Orn structural gap closed; DataProcImm 8,085,504 → 6,701,056.
    `DataProcImm` is now pure high-reg narrowing [2].
  - −159,744: authored LDRB/LDRH/LDRSB/LDRSH_LITERAL_W specs (U=1
    positive-offset PC-relative loads). LoadStoreLiteral 601,088 → 441,344.

## Decoder permissiveness policy (smart-friend review, 2026-06)

When the decoder accepts an encoding ARM ARM marks UNPREDICTABLE or
"SEE <other>", the **default is to narrow the decoder to ARM-strict**
(return `Undefined`), not to keep it permissive. Rationale: compilers
don't emit these; a binary that depends on them is outside the ARM
contract, so failing loudly (`Undefined`) is more debuggable than silently
executing. `CoverageGapReason::DecoderPermissive` is reserved for the
*exception*: a stable real-RP2350 observation we deliberately reproduce, or
a concrete risk of breaking an existing corpus/probe workflow — and is then
labelled "ARM-invalid but RP2350-compatible", kept separate from ordinary
ISA coverage gaps. Mixing is allowed only by this criterion, not per-insn
taste. These are decoder *public-contract* decisions → human-reviewed;
agents only do the post-decision mechanical narrow + annotate + tests +
count update.

Immediate **under-modelling** (e.g. `LDR_W` modelling only word-aligned
imm12) is the opposite case — the encoding is ISA-valid, the spec is too
narrow. **Widen the spec** to the raw `imm12`/`imm8` domain (one family at
a time; fix the operand field, init unaligned memory in setup, prove via
runner proptest AND the full sweep — proptest = semantics, sweep =
encoding-domain).

Pending decisions under this policy (need a green light before applying):
- **Decoder-narrow**: CLZ/RBIT `hw2[3:0] != Rm`; LoadStore T4 `P1U1W0`.
- **Spec-widen**: `LDR_W`/`STR_W`/`LDRH_W`/`STRH_W`/`LDRSH_W` imm12 →
  full 12-bit; the `_NEG_W` imm8 analogues.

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
- **T4 P1U1W0 is decoder-permissive, not a missing spec [1].** Per ARMv8-M,
  LDR(imm) T4 with `P=1,U=1,W=0` is "SEE LDR(imm) T3" — i.e. that T4 bit
  pattern is UNDEFINED (the positive-offset no-writeback case belongs to
  T3). The decoder currently accepts it as `LoadStoreImm{idx,!wback}`.
  Like CLZ/RBIT, the clean fix is **decoder-side narrowing** (return
  Undefined for T4 P1U1W0), a behaviour change to surface, not authoring.
- **T4 P1U0W0 (negative offset)** residual: `LDR_NEG_W` likewise models an
  aligned imm8 subset; same widen-the-imm-domain question as T3.

So the LoadStore offset gap needs *decisions* (decoder-narrow T4 P1U1W0;
widen the aligned-only imm domains), not blind spec fan-out. The cleanly
fan-out-able LoadStore authoring (literal U=1 forms) is already done.

## TODO (other selectors)

- PreloadHint (155,648): PLD/PLI variants beyond PLD_IMM/PLI_IMM.
- Mrs/Msr SYSm, Movw/Movt/Addw/Subw Rd, bitfield ops: bisect [2a]/[2b].
- Clz/Rbit [1]: close via decoder narrowing (require hw2[3:0]==Rm; the
  decoder is currently permissive there). See smart-friend review.
