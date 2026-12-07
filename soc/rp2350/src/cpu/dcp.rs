//! RP2350 double-precision coprocessor (DCP, CP4 / CP5) — Phase R-4 coproc
//! Step 3 (DCP step A: dadd / dsub / dcmp / dclassify + state save/restore;
//! DCP step B: dmul, int / float / double conversions and single-precision
//! fadd / fsub / fmul / fcmp / fclassify).
//!
//! Sources: RP2350 datasheet §3.6.2 (outline only: register widths, the
//! instruction list, the 'engaged' flag and the save/restore protocol) and
//! the pico-sdk (2.x) `hardware_dcp/dcp_instr.inc.S` (mnemonic → encoding),
//! `dcp_canned.inc.S` (canned sequences) and `pico_double/double_aeabi_dcp.S`
//! / `double_fma_dcp.S` / `pico_float/float_aeabi_dcp.S` / `runtime_init.c`,
//! which show how the SDK consumes the results. No public document or
//! open-source model of the DCP internals exists (the `rp2350-emu` crate
//! models an unrelated, SDK incompatible encoding), so everything below the
//! SDK-observable surface is **Inferred** and **HIL-unverified**.
//!
//! # Fidelity model
//!
//! Every in-scope instruction is modelled on the six architected words
//! (`xm`, `ym`, the 14-bit exponents, the 4-bit flags, the 9-bit status)
//! with the datapath the datasheet describes:
//!
//! * `WXUP` / `WYUP` unpack a binary64 into `m = 01.f << 10` (Q62), the raw
//!   biased exponent and the sign / zero / inf / NaN flags. Subnormal inputs
//!   are classified zero ([`FTZ_POLICY`]). `WXYU` unpacks two binary32 the
//!   same way (`01.f << 39`) with the exponent re-biased to the binary64
//!   bias ([`F32_REBIAS`]), so every later step works on one exponent scale.
//! * `ADD0` compares |X| with |Y| (zero-flagged operands compare as the
//!   smallest magnitude) and records the alignment shift `min(|xe-ye|, 63)`
//!   and the magnitude comparison in the status register.
//! * `ADD1` / `SUB1` add or subtract the aligned magnitudes (the smaller
//!   operand is shifted right with a sticky bit jammed into bit 0) into
//!   `xm`, and move the larger exponent into `xe`. The *effective*
//!   operation is decided by the flag signs and ADD vs SUB.
//! * `NRDD` / `NRDF` normalise `xm` to bit 62 and round to 53 / 24 bits,
//!   round-to-nearest-even on the guard bits below. `NTDC` / `NRDC`
//!   normalise and truncate / round (nearest-even) at the 53-bit position,
//!   which after a conversion `ADD1` against [`CONV_BIAS`] is the integer
//!   position.
//! * dmul: `RXMS s=0` / `RYMS s=0` return the raw Q62 mantissas; the CPU
//!   forms the 128-bit product; `WXMS` keeps only "low 64 bits non-zero" in
//!   `xm` bit 0 (sticky), `WXMO` writes the high 64 bits (Q60) ORed with that
//!   sticky bit, adds the exponents ([`MUL_EXP_BIAS`]) and XORs the sign into
//!   `xf` (the class flags of both operands stay in `xf` / `yf`). `WXFM` is
//!   the same without the OR (fmul: `RXYH` returns the Q30 high words, the
//!   CPU's 32×32 product is Q60).
//! * Conversions: `WXIC` / `WXUC` write `X = 2^52 + 2^32 + int` and
//!   `Y = 2^52 + 2^32` (datasheet), so `ADD0; SUB1` leaves exactly `int`;
//!   `WXDC` / `WXFC` write the unpacked operand into X and `Y = ±(2^52 +
//!   2^32)` with X's sign, so `ADD0; ADD1` places |X| + 2^52 + 2^32 with the
//!   integer part at the 53-bit rounding position and `RDIC` / `RDUC` read
//!   the integer back with saturation ([`CONVERSION_NAN_POLICY`]).
//! * The packing reads (`RDDA` / `RDDS` / `RDDM` / `RDDG`, `RDFA` / `RDFS` /
//!   `RDFM` / `RDFG`) pack `X`, deriving the result sign and every special
//!   case (NaN, Inf, ±0, exact cancellation, Inf × 0, overflow, FTZ
//!   underflow) from the flags and the ADD0 comparison that are still in the
//!   registers — which is why each terminal read exists per operation.
//!
//! There is **no emulator-only shadow state**: the final IEEE result is a
//! pure function of the architected words, so the SDK save/restore
//! protocol (`PXMD`/`PYMD`/`REFD` → `WXMD`/`WYMD`/`WEFD`) between any two
//! instructions of a canned sequence cannot change a result (the dmul
//! sticky bit lives in `xm` bit 0 between `WXMS` and `WXMO`).
//!
//! Guaranteed: the pico-sdk canned sequences `dcp_dadd_m`, `dcp_dsub_m`,
//! `dcp_dmul_m`, `dcp_dcmp_m`, `dcp_dclassify_m`, `dcp_fadd_m`,
//! `dcp_fsub_m`, `dcp_fmul_m`, `dcp_fxprod_m`, `dcp_fcmp_m`,
//! `dcp_fclassify_m`, `dcp_float2double_m`, `dcp_double2float_m`,
//! `dcp_{int,uint}2{double,float}_m`, `dcp_{double,float}2{int,uint}_m` and
//! their `_r_m` (rounding) forms return IEEE results (RNE, denormals flushed
//! to zero on input and output, default NaN; integer results truncate /
//! round-to-nearest-even and saturate), the SDK observable bit layouts
//! (`PEFD` flags, processed status, `RXVD`), the engaged-flag protocol and
//! CP4 / CP5 independence. Not guaranteed: intermediate register bit
//! patterns (in particular the `RXMS` / `RYMS` / `RXYH` read layouts beyond
//! what the SDK multiply needs), `VERSION`, non-canned instruction
//! sequences, NaN payloads, timing.
//!
//! Out of scope (listed instructions answer [`DcpFault::Unimplemented`],
//! which halts the core with `CpuError::Unimplemented`): ddiv, dsqrt, fdiv,
//! fsqrt (and the `_fast` variants) and FMA — their initial approximation
//! tables need HIL data — and everything only they use (`WXDD`, `WXDQ`,
//! `WXFD`, `WXFQ`, `SQR0`, `NORM`, `RDFD`, `RDFQ`, `RYMR`, `RXMQ`, `RDDD`,
//! `RDDQ`, `RXMS` / `RYMS` with `s != 0`, and their `P` forms).
//! Encodings the SDK does not list (any `MCR`, `CDP2`, `MCRR2`, other
//! opc1/CRn/CRm/opc2 values) are UNDEFINED ([`DcpFault::Undefined`] →
//! UNDEFINSTR, not modelled → halt); silicon decode of unlisted encodings is
//! HIL-unverified.
//!
//! Delay: none. Every DCP instruction is single-cycle and never stalls the
//! CPU (datasheet §3.6.2.2).

use super::coproc::{CoprocRequest, CoprocResponse};

// ----- architected state layout (Inferred unless stated) ---------------

/// Flag bit: sign (1 = negative). Sign at REFD/PEFD bit 31 is SDK-observable
/// (`double_fma_dcp.S`).
pub const FLAG_SIGN: u8 = 0b1000;
/// Flag bit: zero (including a flushed subnormal).
pub const FLAG_ZERO: u8 = 0b0100;
/// Flag bit: infinity.
pub const FLAG_INF: u8 = 0b0010;
/// Flag bit: NaN.
pub const FLAG_NAN: u8 = 0b0001;
/// zero | inf | NaN occupy REFD/PEFD bits 30..28 — SDK-observable
/// (`double_fma_dcp.S` tests `0x7000_0000`). The order inside those three
/// bits (zero=30, inf=29, NaN=28 → Z, C, V through `RXVD APSR_nzcv`) is
/// Inferred.
pub const FLAG_CLASS_MASK: u8 = FLAG_ZERO | FLAG_INF | FLAG_NAN;

/// Status bits [5:0]: alignment shift recorded by ADD0 (datasheet).
pub const STATUS_SHIFT_MASK: u16 = 0x3F;
/// Status bit 6: |X| > |Y| (datasheet: "next two bits"; encoding Inferred).
pub const STATUS_X_GT_Y: u16 = 1 << 6;
/// Status bit 7: |X| < |Y|. Neither bit set = |X| == |Y|.
pub const STATUS_X_LT_Y: u16 = 1 << 7;
/// Status bit 8: the 'engaged' flag (datasheet: the final status bit).
pub const STATUS_ENGAGED: u16 = 1 << 8;
/// All nine status bits.
pub const STATUS_MASK: u16 = 0x1FF;

/// Exponent registers are 14 bits wide (datasheet). Values are stored
/// masked and read back sign-extended.
pub const EXP_MASK: u16 = 0x3FFF;

/// REFD / WEFD word layout (Inferred apart from the flag nibble):
/// `lo = xf << 28 | status << 14 | xe`, `hi = yf << 28 | ye`. The other
/// bits read as zero and are ignored by WEFD. Deliberate choice: carrying
/// them through a save/restore would need storage outside the documented
/// registers, and no SDK code observes them (HIL-unverified; revisit if a
/// HIL diff shows REFD returning non-zero there).
pub const REFD_FLAG_SHIFT: u32 = 28;
pub const REFD_STATUS_SHIFT: u32 = 14;

/// `RXVD` low bits: the DCP version number. The value is not documented and
/// the SDK never checks it (searched pico-sdk 2.3), so this is a
/// deterministic placeholder (Inferred, HIL-unverified).
pub const DCP_VERSION_PLACEHOLDER: u32 = 0;

/// NaN produced by any RDDA/RDDS whose result is NaN (NaN operand,
/// Inf − Inf). The adder overwrites `xm`, so no operand payload survives to
/// the packing read; the default NaN is the natural hardware answer but is
/// Inferred / HIL-unverified.
pub const DEFAULT_NAN: u64 = 0x7FF8_0000_0000_0000;

/// Denormal policy (datasheet §3.6.2.9: "denormals are flushed to zero on
/// input and output"): subnormal inputs are classified as zero with their
/// sign, and a result whose rounded biased exponent is < 1 is returned as a
/// zero carrying the result sign. Tininess is detected after rounding (for
/// add/sub a subnormal result is always exact, so before/after does not
/// matter). HIL-unverified.
pub const FTZ_POLICY: &str = "flush-to-signed-zero on input and output";

/// NaN produced by the single-precision packing reads (`RDFA` / `RDFS` /
/// `RDFM` / `RDFG`): the binary32 default NaN, by analogy with
/// [`DEFAULT_NAN`] (Inferred / HIL-unverified).
pub const DEFAULT_NAN_F32: u32 = 0x7FC0_0000;

/// `WXYU` / `WXFC` re-bias a binary32 exponent field to the binary64 bias
/// (`1023 - 127`). Inferred: the datasheet's `WXFC` aligns a binary32
/// operand against `Y = 2^52 + 2^32` with the shared ADD0 / ADD1 datapath
/// and `dcp_fxprod_m` packs a binary32 × binary32 product with the
/// double-precision `WXMO` / `RDDM`, both of which need a common exponent
/// scale.
pub const F32_REBIAS: u16 = 1023 - 127;

/// Exponent arithmetic of `WXMO` / `WXFM`: `xe := xe + ye - MUL_EXP_BIAS`.
/// The product of two Q62 mantissas has its high 64 bits in Q60, i.e. the
/// written mantissa reads as a quarter of the product when taken as Q62,
/// hence `1023 - 2` (Inferred; only the packed result is observable).
pub const MUL_EXP_BIAS: i32 = 1023 - 2;

/// `Y` operand of the conversion writes (datasheet table 114: "Y=2^52+2^32")
/// as binary64 bits. `WXIC` / `WXUC` write `X = CONV_BIAS + int` so that
/// `SUB1` leaves the integer; `WXDC` / `WXFC` give `Y` the sign of `X`
/// (Inferred: the SDK's `__aeabi_d2iz` truncates towards zero and
/// `double2int` (towards -Inf) subtracts one afterwards for negative
/// non-integers, so the hardware conversion must truncate the magnitude).
pub const CONV_BIAS: u64 = 0x433 << 52 | 1 << 32;
/// Biased exponent of [`CONV_BIAS`] (2^52): after a conversion ADD1 whose
/// result still fits below 2^53, `xe` holds this value and bit 10 of `xm`
/// is the integer's unit bit.
pub const CONV_EXP: u16 = 0x433;

/// Integer conversion policy of `RDIC` / `RDUC` (Inferred, HIL-unverified):
/// out-of-range values and ±Inf saturate (signed: `i32::MIN` / `i32::MAX`;
/// unsigned: 0 for any negative value, `u32::MAX` above), NaN reads 0. The
/// SDK's `double2fix_z` routes ±Inf around the DCP "since the mantissa bits
/// may have been non zero which is a NaN", which implies a DCP NaN result
/// that differs from saturation; 0 also matches Arm `VCVT` and Rust `as`.
pub const CONVERSION_NAN_POLICY: &str = "NaN -> 0, out of range -> saturate";

/// Per-instance DCP register state. Six 32-bit words of architected state:
/// `xm`, `ym` (64 bits each), and `REFD` (exponents, flags, status).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize,
)]
pub struct DcpState {
    /// X mantissa (Q62 after an unpack: bit 62 = implicit one).
    pub xm: u64,
    /// Y mantissa.
    pub ym: u64,
    /// X exponent (14 bits, raw biased exponent after an unpack).
    pub xe: u16,
    /// Y exponent (14 bits).
    pub ye: u16,
    /// X flags (4 bits: [`FLAG_SIGN`] | [`FLAG_ZERO`] | [`FLAG_INF`] | [`FLAG_NAN`]).
    pub xf: u8,
    /// Y flags (4 bits).
    pub yf: u8,
    /// Status (9 bits: shift, magnitude comparison, engaged).
    pub status: u16,
}

impl DcpState {
    /// The 'engaged' flag: a canned sequence is in progress.
    pub fn engaged(&self) -> bool {
        self.status & STATUS_ENGAGED != 0
    }

    fn set_engaged(&mut self, on: bool) {
        if on {
            self.status |= STATUS_ENGAGED;
        } else {
            self.status &= !STATUS_ENGAGED;
        }
    }

    /// REFD / PEFD words (`lo`, `hi`).
    pub fn refd(&self) -> (u32, u32) {
        let lo = (self.xf as u32 & 0xF) << REFD_FLAG_SHIFT
            | (self.status as u32 & STATUS_MASK as u32) << REFD_STATUS_SHIFT
            | (self.xe & EXP_MASK) as u32;
        let hi = (self.yf as u32 & 0xF) << REFD_FLAG_SHIFT | (self.ye & EXP_MASK) as u32;
        (lo, hi)
    }

    /// WEFD: restore exponents, flags and status (including engaged).
    pub fn wefd(&mut self, lo: u32, hi: u32) {
        self.xf = (lo >> REFD_FLAG_SHIFT) as u8;
        self.status = (lo >> REFD_STATUS_SHIFT) as u16 & STATUS_MASK;
        self.xe = lo as u16 & EXP_MASK;
        self.yf = (hi >> REFD_FLAG_SHIFT) as u8;
        self.ye = hi as u16 & EXP_MASK;
    }
}

// ----- instruction set ---------------------------------------------------

/// Every DCP mnemonic of the datasheet tables 109-111 (encodings from the
/// pico-sdk `dcp_instr.inc.S`). Reads carry their `P` (peek, `MRC2` /
/// `MRRC2`) form in [`DcpInsn::peek`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DcpOp {
    // MCRR p4, #opc1, Rt, Rt2, CRm
    Wxmd,
    Wymd,
    Wefd,
    Wxup,
    Wyup,
    Wxyu,
    Wxms,
    Wxmo,
    Wxdd,
    Wxdq,
    Wxuc,
    Wxic,
    Wxdc,
    Wxfc,
    Wxfm,
    Wxfd,
    Wxfq,
    // CDP p4, #opc1, c0, c0, CRm, #opc2
    Init,
    Add0,
    Add1,
    Sub1,
    Sqr0,
    Norm,
    Nrdf,
    Nrdd,
    Ntdc,
    Nrdc,
    // MRC{2} p4, #0, Rt, c0, CRm, #opc2
    Rxvd,
    Rcmp,
    Rdfa,
    Rdfs,
    Rdfm,
    Rdfd,
    Rdfq,
    Rdfg,
    Rdic,
    Rduc,
    // MRRC{2} p4, #opc1, Rt, Rt2, CRm
    Rxmd,
    Rymd,
    Refd,
    /// `RXMS s` (opc1 = s).
    Rxms(u8),
    /// `RYMS s` (opc1 = s).
    Ryms(u8),
    Rxyh,
    Rymr,
    Rxmq,
    Rdda,
    Rdds,
    Rddm,
    Rddd,
    Rddq,
    Rddg,
}

/// A decoded DCP instruction: the operation plus the `P` (peek) flag of the
/// `MRC2` / `MRRC2` read forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DcpInsn {
    pub op: DcpOp,
    pub peek: bool,
}

/// How an instruction affects the engaged flag (datasheet §3.6.2.3-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngagedEffect {
    /// Start / middle of a canned sequence: set (writes, CDPs, `R` forms of
    /// the mid-sequence reads). `P` forms of those reads preserve instead.
    Set,
    /// End of a canned sequence: the `R` form clears, the `P` form
    /// preserves. Also `RYMD` (the last save read).
    ClearUnlessPeek,
    /// `RXMD` == `PXMD` and `REFD` == `PEFD`: always preserve.
    Preserve,
    /// `WEFD`: loaded from the written status word.
    Restore,
    /// `INIT`: zero every register, engaged included (Inferred).
    Zero,
}

impl DcpOp {
    /// Whether this step models the instruction (else `Unimplemented`).
    pub fn is_implemented(self) -> bool {
        use DcpOp::*;
        matches!(
            self,
            Wxmd | Wymd
                | Wefd
                | Wxup
                | Wyup
                | Wxyu
                | Wxms
                | Wxmo
                | Wxuc
                | Wxic
                | Wxdc
                | Wxfc
                | Wxfm
                | Init
                | Add0
                | Add1
                | Sub1
                | Nrdf
                | Nrdd
                | Ntdc
                | Nrdc
                | Rxvd
                | Rcmp
                | Rdfa
                | Rdfs
                | Rdfm
                | Rdfg
                | Rdic
                | Rduc
                | Rxmd
                | Rymd
                | Refd
                | Rxms(0)
                | Ryms(0)
                | Rxyh
                | Rdda
                | Rdds
                | Rddm
                | Rddg
        )
    }

    /// The instruction's effect on the engaged flag.
    pub fn engaged_effect(self) -> EngagedEffect {
        use DcpOp::*;
        match self {
            Wefd => EngagedEffect::Restore,
            Init => EngagedEffect::Zero,
            Rxmd | Refd => EngagedEffect::Preserve,
            Rxvd | Rcmp | Rdfa | Rdfs | Rdfm | Rdfd | Rdfq | Rdfg | Rdic | Rduc | Rymd | Rdda
            | Rdds | Rddm | Rddd | Rddq | Rddg => EngagedEffect::ClearUnlessPeek,
            _ => EngagedEffect::Set,
        }
    }
}

impl DcpOp {
    /// Every mnemonic (with `RXMS` / `RYMS` for all 16 shift values).
    pub fn all() -> Vec<DcpOp> {
        use DcpOp::*;
        let mut ops = vec![
            Wxmd, Wymd, Wefd, Wxup, Wyup, Wxyu, Wxms, Wxmo, Wxdd, Wxdq, Wxuc, Wxic, Wxdc, Wxfc,
            Wxfm, Wxfd, Wxfq, Init, Add0, Add1, Sub1, Sqr0, Norm, Nrdf, Nrdd, Ntdc, Nrdc, Rxvd,
            Rcmp, Rdfa, Rdfs, Rdfm, Rdfd, Rdfq, Rdfg, Rdic, Rduc, Rxmd, Rymd, Refd, Rxyh, Rymr,
            Rxmq, Rdda, Rdds, Rddm, Rddd, Rddq, Rddg,
        ];
        ops.extend((0..16).map(Rxms));
        ops.extend((0..16).map(Ryms));
        ops
    }

    /// Whether this is a read (`MRC` / `MRRC`), i.e. has a `P` form.
    pub fn is_read(self) -> bool {
        matches!(
            DcpInsn {
                op: self,
                peek: false
            }
            .request(0, 0),
            CoprocRequest::Mrc { .. } | CoprocRequest::Mrrc { .. }
        )
    }
}

impl DcpInsn {
    /// `R` (or write / CDP) form of `op`.
    pub fn r(op: DcpOp) -> Self {
        Self { op, peek: false }
    }

    /// `P` (peek) form of a read.
    pub fn p(op: DcpOp) -> Self {
        Self { op, peek: true }
    }

    /// Encode as the request the CPU presents to the coprocessor (inverse of
    /// [`decode`]; `lo` / `hi` are the MCRR operands and ignored otherwise).
    pub fn request(self, lo: u32, hi: u32) -> CoprocRequest {
        use DcpOp::*;
        let two = self.peek;
        let mcrr = |opc1, crm| CoprocRequest::Mcrr {
            two: false,
            opc1,
            crm,
            lo,
            hi,
        };
        let cdp = |opc1, crm, opc2| CoprocRequest::Cdp {
            two: false,
            opc1,
            crd: 0,
            crn: 0,
            crm,
            opc2,
        };
        let mrc = |crm, opc2| CoprocRequest::Mrc {
            two,
            opc1: 0,
            crn: 0,
            crm,
            opc2,
        };
        let mrrc = |opc1, crm| CoprocRequest::Mrrc { two, opc1, crm };
        match self.op {
            Wxmd => mcrr(0, 0),
            Wymd => mcrr(0, 1),
            Wefd => mcrr(0, 2),
            Wxup => mcrr(1, 0),
            Wyup => mcrr(1, 1),
            Wxyu => mcrr(1, 2),
            Wxms => mcrr(2, 0),
            Wxmo => mcrr(3, 0),
            Wxdd => mcrr(4, 0),
            Wxdq => mcrr(5, 0),
            Wxuc => mcrr(6, 0),
            Wxic => mcrr(7, 0),
            Wxdc => mcrr(8, 0),
            Wxfc => mcrr(9, 2),
            Wxfm => mcrr(10, 0),
            Wxfd => mcrr(11, 0),
            Wxfq => mcrr(12, 0),
            Init => cdp(0, 0, 0),
            Add0 => cdp(0, 1, 0),
            Add1 => cdp(1, 1, 0),
            Sub1 => cdp(1, 1, 1),
            Sqr0 => cdp(2, 1, 0),
            Norm => cdp(8, 2, 0),
            Nrdf => cdp(8, 2, 1),
            Nrdd => cdp(8, 0, 1),
            Ntdc => cdp(8, 0, 2),
            Nrdc => cdp(8, 0, 3),
            Rxvd => mrc(0, 0),
            Rcmp => mrc(0, 1),
            Rdfa => mrc(2, 0),
            Rdfs => mrc(2, 1),
            Rdfm => mrc(2, 2),
            Rdfd => mrc(2, 3),
            Rdfq => mrc(2, 4),
            Rdfg => mrc(2, 5),
            Rdic => mrc(3, 0),
            Rduc => mrc(3, 1),
            Rxmd => mrrc(0, 8),
            Rymd => mrrc(0, 9),
            Refd => mrrc(0, 10),
            Rxms(s) => mrrc(s, 4),
            Ryms(s) => mrrc(s, 5),
            Rxyh => mrrc(1, 1),
            Rymr => mrrc(2, 1),
            Rxmq => mrrc(4, 1),
            Rdda => mrrc(1, 0),
            Rdds => mrrc(3, 0),
            Rddm => mrrc(5, 0),
            Rddd => mrrc(7, 0),
            Rddq => mrrc(9, 0),
            Rddg => mrrc(11, 0),
        }
    }
}

/// Every macro of pico-sdk `hardware_dcp/dcp_instr.inc.S`, assembled by
/// `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` with Rt=r3 (MRC), Rt=r1 /
/// Rt2=r2 (MCRR / MRRC) and s=3 (RXMS / RYMS). `tests/dcp_e2e.rs`
/// re-assembles the pinned pico-sdk submodule's macro file and checks this table.
pub const SDK_ENCODINGS: &[(&str, u16, u16)] = &[
    ("INIT", 0xEE00, 0x0400),
    ("ADD0", 0xEE00, 0x0401),
    ("ADD1", 0xEE10, 0x0401),
    ("SUB1", 0xEE10, 0x0421),
    ("SQR0", 0xEE20, 0x0401),
    ("NORM", 0xEE80, 0x0402),
    ("NRDF", 0xEE80, 0x0422),
    ("NRDD", 0xEE80, 0x0420),
    ("NTDC", 0xEE80, 0x0440),
    ("NRDC", 0xEE80, 0x0460),
    ("WXMD", 0xEC42, 0x1400),
    ("WYMD", 0xEC42, 0x1401),
    ("WEFD", 0xEC42, 0x1402),
    ("WXUP", 0xEC42, 0x1410),
    ("WYUP", 0xEC42, 0x1411),
    ("WXYU", 0xEC42, 0x1412),
    ("WXMS", 0xEC42, 0x1420),
    ("WXMO", 0xEC42, 0x1430),
    ("WXDD", 0xEC42, 0x1440),
    ("WXDQ", 0xEC42, 0x1450),
    ("WXUC", 0xEC42, 0x1460),
    ("WXIC", 0xEC42, 0x1470),
    ("WXDC", 0xEC42, 0x1480),
    ("WXFC", 0xEC42, 0x1492),
    ("WXFM", 0xEC42, 0x14A0),
    ("WXFD", 0xEC42, 0x14B0),
    ("WXFQ", 0xEC42, 0x14C0),
    ("RXVD", 0xEE10, 0x3410),
    ("RCMP", 0xEE10, 0x3430),
    ("RDFA", 0xEE10, 0x3412),
    ("RDFS", 0xEE10, 0x3432),
    ("RDFM", 0xEE10, 0x3452),
    ("RDFD", 0xEE10, 0x3472),
    ("RDFQ", 0xEE10, 0x3492),
    ("RDFG", 0xEE10, 0x34B2),
    ("RDIC", 0xEE10, 0x3413),
    ("RDUC", 0xEE10, 0x3433),
    ("RXMD", 0xEC52, 0x1408),
    ("RYMD", 0xEC52, 0x1409),
    ("REFD", 0xEC52, 0x140A),
    ("RXMS", 0xEC52, 0x1434),
    ("RYMS", 0xEC52, 0x1435),
    ("RXYH", 0xEC52, 0x1411),
    ("RYMR", 0xEC52, 0x1421),
    ("RXMQ", 0xEC52, 0x1441),
    ("RDDA", 0xEC52, 0x1410),
    ("RDDS", 0xEC52, 0x1430),
    ("RDDM", 0xEC52, 0x1450),
    ("RDDD", 0xEC52, 0x1470),
    ("RDDQ", 0xEC52, 0x1490),
    ("RDDG", 0xEC52, 0x14B0),
    ("PXVD", 0xFE10, 0x3410),
    ("PCMP", 0xFE10, 0x3430),
    ("PDFA", 0xFE10, 0x3412),
    ("PDFS", 0xFE10, 0x3432),
    ("PDFM", 0xFE10, 0x3452),
    ("PDFD", 0xFE10, 0x3472),
    ("PDFQ", 0xFE10, 0x3492),
    ("PDFG", 0xFE10, 0x34B2),
    ("PDIC", 0xFE10, 0x3413),
    ("PDUC", 0xFE10, 0x3433),
    ("PXMD", 0xFC52, 0x1408),
    ("PYMD", 0xFC52, 0x1409),
    ("PEFD", 0xFC52, 0x140A),
    ("PXMS", 0xFC52, 0x1434),
    ("PYMS", 0xFC52, 0x1435),
    ("PXYH", 0xFC52, 0x1411),
    ("PYMR", 0xFC52, 0x1421),
    ("PXMQ", 0xFC52, 0x1441),
    ("PDDA", 0xFC52, 0x1410),
    ("PDDS", 0xFC52, 0x1430),
    ("PDDM", 0xFC52, 0x1450),
    ("PDDD", 0xFC52, 0x1470),
    ("PDDQ", 0xFC52, 0x1490),
    ("PDDG", 0xFC52, 0x14B0),
];

/// Decode a coprocessor request addressed to CP4 / CP5. `None` = not a
/// listed DCP encoding (UNDEFINED).
pub fn decode(request: &CoprocRequest) -> Option<DcpInsn> {
    use DcpOp::*;
    let insn = |op| Some(DcpInsn { op, peek: false });
    match *request {
        CoprocRequest::Mcrr {
            two: false,
            opc1,
            crm,
            ..
        } => match (opc1, crm) {
            (0, 0) => insn(Wxmd),
            (0, 1) => insn(Wymd),
            (0, 2) => insn(Wefd),
            (1, 0) => insn(Wxup),
            (1, 1) => insn(Wyup),
            (1, 2) => insn(Wxyu),
            (2, 0) => insn(Wxms),
            (3, 0) => insn(Wxmo),
            (4, 0) => insn(Wxdd),
            (5, 0) => insn(Wxdq),
            (6, 0) => insn(Wxuc),
            (7, 0) => insn(Wxic),
            (8, 0) => insn(Wxdc),
            (9, 2) => insn(Wxfc),
            (10, 0) => insn(Wxfm),
            (11, 0) => insn(Wxfd),
            (12, 0) => insn(Wxfq),
            _ => None,
        },
        CoprocRequest::Cdp {
            two: false,
            opc1,
            crd: 0,
            crn: 0,
            crm,
            opc2,
        } => match (opc1, crm, opc2) {
            (0, 0, 0) => insn(Init),
            (0, 1, 0) => insn(Add0),
            (1, 1, 0) => insn(Add1),
            (1, 1, 1) => insn(Sub1),
            (2, 1, 0) => insn(Sqr0),
            (8, 2, 0) => insn(Norm),
            (8, 2, 1) => insn(Nrdf),
            (8, 0, 1) => insn(Nrdd),
            (8, 0, 2) => insn(Ntdc),
            (8, 0, 3) => insn(Nrdc),
            _ => None,
        },
        CoprocRequest::Mrc {
            two,
            opc1: 0,
            crn: 0,
            crm,
            opc2,
        } => {
            let op = match (crm, opc2) {
                (0, 0) => Rxvd,
                (0, 1) => Rcmp,
                (2, 0) => Rdfa,
                (2, 1) => Rdfs,
                (2, 2) => Rdfm,
                (2, 3) => Rdfd,
                (2, 4) => Rdfq,
                (2, 5) => Rdfg,
                (3, 0) => Rdic,
                (3, 1) => Rduc,
                _ => return None,
            };
            Some(DcpInsn { op, peek: two })
        }
        CoprocRequest::Mrrc { two, opc1, crm } => {
            let op = match (crm, opc1) {
                (8, 0) => Rxmd,
                (9, 0) => Rymd,
                (10, 0) => Refd,
                (4, s) => Rxms(s),
                (5, s) => Ryms(s),
                (1, 1) => Rxyh,
                (1, 2) => Rymr,
                (1, 4) => Rxmq,
                (0, 1) => Rdda,
                (0, 3) => Rdds,
                (0, 5) => Rddm,
                (0, 7) => Rddd,
                (0, 9) => Rddq,
                (0, 11) => Rddg,
                _ => return None,
            };
            Some(DcpInsn { op, peek: two })
        }
        _ => None,
    }
}

/// Why the DCP did not complete a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DcpFault {
    /// Not a listed DCP encoding → UNDEFINED.
    Undefined,
    /// A listed DCP instruction outside this step's scope.
    Unimplemented,
}

/// Execute one CPACR-approved request on a DCP instance.
pub fn execute(dcp: &mut DcpState, request: &CoprocRequest) -> Result<CoprocResponse, DcpFault> {
    let insn = decode(request).ok_or(DcpFault::Undefined)?;
    if !insn.op.is_implemented() {
        return Err(DcpFault::Unimplemented);
    }
    let (lo, hi) = match *request {
        CoprocRequest::Mcrr { lo, hi, .. } => (lo, hi),
        _ => (0, 0),
    };
    let was_engaged = dcp.engaged();
    let response = match insn.op {
        DcpOp::Wxmd => {
            dcp.xm = join(lo, hi);
            CoprocResponse::Done
        }
        DcpOp::Wymd => {
            dcp.ym = join(lo, hi);
            CoprocResponse::Done
        }
        DcpOp::Wefd => {
            dcp.wefd(lo, hi);
            CoprocResponse::Done
        }
        DcpOp::Wxup => {
            (dcp.xm, dcp.xe, dcp.xf) = unpack(join(lo, hi));
            CoprocResponse::Done
        }
        DcpOp::Wyup => {
            (dcp.ym, dcp.ye, dcp.yf) = unpack(join(lo, hi));
            CoprocResponse::Done
        }
        DcpOp::Wxyu => {
            (dcp.xm, dcp.xe, dcp.xf) = unpack_f32(lo);
            (dcp.ym, dcp.ye, dcp.yf) = unpack_f32(hi);
            CoprocResponse::Done
        }
        DcpOp::Wxms => {
            dcp.xm = (lo | hi != 0) as u64;
            CoprocResponse::Done
        }
        DcpOp::Wxmo => {
            let sticky = dcp.xm & 1;
            write_product(dcp, join(lo, hi) | sticky);
            CoprocResponse::Done
        }
        DcpOp::Wxfm => {
            write_product(dcp, join(lo, hi));
            CoprocResponse::Done
        }
        DcpOp::Wxuc => {
            write_int_conversion(dcp, lo as u64);
            CoprocResponse::Done
        }
        DcpOp::Wxic => {
            write_int_conversion(dcp, lo as i32 as i64 as u64);
            CoprocResponse::Done
        }
        DcpOp::Wxdc => {
            (dcp.xm, dcp.xe, dcp.xf) = unpack(join(lo, hi));
            write_conversion_y(dcp);
            CoprocResponse::Done
        }
        DcpOp::Wxfc => {
            (dcp.xm, dcp.xe, dcp.xf) = unpack_f32(lo);
            write_conversion_y(dcp);
            CoprocResponse::Done
        }
        DcpOp::Init => {
            *dcp = DcpState::default();
            CoprocResponse::Done
        }
        DcpOp::Add0 => {
            add0(dcp);
            CoprocResponse::Done
        }
        DcpOp::Add1 => {
            add1(dcp, false);
            CoprocResponse::Done
        }
        DcpOp::Sub1 => {
            add1(dcp, true);
            CoprocResponse::Done
        }
        DcpOp::Nrdd => {
            normalise_round(dcp, F64.guard, Rounding::NearestEven);
            CoprocResponse::Done
        }
        DcpOp::Nrdf => {
            normalise_round(dcp, F32.guard, Rounding::NearestEven);
            CoprocResponse::Done
        }
        DcpOp::Ntdc => {
            normalise_round(dcp, F64.guard, Rounding::Truncate);
            CoprocResponse::Done
        }
        DcpOp::Nrdc => {
            normalise_round(dcp, F64.guard, Rounding::NearestEven);
            CoprocResponse::Done
        }
        DcpOp::Rxvd => {
            CoprocResponse::Word((dcp.xf as u32 & 0xF) << REFD_FLAG_SHIFT | DCP_VERSION_PLACEHOLDER)
        }
        DcpOp::Rcmp => CoprocResponse::Word(processed_status(dcp, was_engaged)),
        DcpOp::Rxmd => split(dcp.xm),
        DcpOp::Rymd => split(dcp.ym),
        DcpOp::Refd => {
            let (lo, hi) = dcp.refd();
            CoprocResponse::Pair { lo, hi }
        }
        DcpOp::Rxms(0) => split(dcp.xm),
        DcpOp::Ryms(0) => split(dcp.ym),
        DcpOp::Rxyh => CoprocResponse::Pair {
            lo: (dcp.xm >> 32) as u32,
            hi: (dcp.ym >> 32) as u32,
        },
        DcpOp::Rdda => split(pack_add(dcp, false, &F64)),
        DcpOp::Rdds => split(pack_add(dcp, true, &F64)),
        DcpOp::Rddm => split(pack_mul(dcp, &F64)),
        DcpOp::Rddg => split(pack_general(dcp, &F64)),
        DcpOp::Rdfa => CoprocResponse::Word(pack_add(dcp, false, &F32) as u32),
        DcpOp::Rdfs => CoprocResponse::Word(pack_add(dcp, true, &F32) as u32),
        DcpOp::Rdfm => CoprocResponse::Word(pack_mul(dcp, &F32) as u32),
        DcpOp::Rdfg => CoprocResponse::Word(pack_general(dcp, &F32) as u32),
        DcpOp::Rdic => CoprocResponse::Word(read_int(dcp) as u32),
        DcpOp::Rduc => CoprocResponse::Word(read_uint(dcp)),
        op => unreachable!("{op:?} is not implemented"),
    };
    match insn.op.engaged_effect() {
        EngagedEffect::Set if !insn.peek => dcp.set_engaged(true),
        EngagedEffect::ClearUnlessPeek if !insn.peek => dcp.set_engaged(false),
        // Peek forms, RXMD / REFD, WEFD (already loaded) and INIT (zeroed).
        _ => {}
    }
    Ok(response)
}

fn join(lo: u32, hi: u32) -> u64 {
    (hi as u64) << 32 | lo as u64
}

fn split(v: u64) -> CoprocResponse {
    CoprocResponse::Pair {
        lo: v as u32,
        hi: (v >> 32) as u32,
    }
}

/// Sign-extend a 14-bit exponent register.
fn exp_value(e: u16) -> i32 {
    ((e as i32) << 18) >> 18
}

fn exp_reg(e: i32) -> u16 {
    e as u16 & EXP_MASK
}

const FRAC_MASK: u64 = (1 << 52) - 1;
const F32_FRAC_MASK: u32 = (1 << 23) - 1;
/// Mantissa bit of the implicit one after an unpack (Q62).
const M_ONE: u64 = 1 << 62;

/// A packed result format: binary64 or binary32. The internal exponent is
/// always on the binary64 scale ([`F32_REBIAS`]).
#[derive(Debug)]
struct Format {
    /// Guard bits below the significand in a normalised `xm` (bit 62 = the
    /// implicit one): 10 for binary64, 39 for binary32.
    guard: u32,
    /// Fraction field width.
    frac_bits: u32,
    /// All-ones exponent field (Inf / NaN).
    exp_max: i32,
    /// Sign bit of the packed format.
    sign: u64,
    /// Internal (binary64-biased) exponent minus the packed exponent field.
    rebias: i32,
    /// Default NaN.
    nan: u64,
}

const F64: Format = Format {
    guard: 10,
    frac_bits: 52,
    exp_max: 0x7FF,
    sign: 1 << 63,
    rebias: 0,
    nan: DEFAULT_NAN,
};

const F32: Format = Format {
    guard: 39,
    frac_bits: 23,
    exp_max: 0xFF,
    sign: 1 << 31,
    rebias: F32_REBIAS as i32,
    nan: DEFAULT_NAN_F32 as u64,
};

impl Format {
    fn signed(&self, neg: bool, mag: u64) -> u64 {
        if neg { self.sign | mag } else { mag }
    }

    fn inf(&self) -> u64 {
        (self.exp_max as u64) << self.frac_bits
    }

    /// Pack a finite non-zero `X` after normalisation and rounding:
    /// overflow → Inf, rounded biased exponent < 1 → signed zero (FTZ).
    fn finite(&self, neg: bool, xe: u16, xm: u64) -> u64 {
        let e = exp_value(xe) - self.rebias;
        if e >= self.exp_max {
            self.signed(neg, self.inf())
        } else if e <= 0 {
            self.signed(neg, 0)
        } else {
            let frac = (xm >> self.guard) & ((1 << self.frac_bits) - 1);
            self.signed(neg, (e as u64) << self.frac_bits | frac)
        }
    }
}

/// 'Write unpacked': mantissa `01.f` followed by zeros, raw exponent field,
/// flags. A zero exponent (zero or subnormal) is classified zero (FTZ).
fn unpack(bits: u64) -> (u64, u16, u8) {
    let exp = (bits >> 52) as u16 & 0x7FF;
    let frac = bits & FRAC_MASK;
    let flags = class_flags(bits >> 63 != 0, exp == 0, exp == 0x7FF, frac != 0);
    (M_ONE | frac << F64.guard, exp, flags)
}

/// Single-precision unpack (`WXYU` / `WXFC`): as [`unpack`], with the
/// exponent field re-biased by [`F32_REBIAS`].
fn unpack_f32(bits: u32) -> (u64, u16, u8) {
    let exp = (bits >> 23) as u16 & 0xFF;
    let frac = bits & F32_FRAC_MASK;
    let flags = class_flags(bits >> 31 != 0, exp == 0, exp == 0xFF, frac != 0);
    (M_ONE | (frac as u64) << F32.guard, exp + F32_REBIAS, flags)
}

fn class_flags(neg: bool, exp_zero: bool, exp_max: bool, frac: bool) -> u8 {
    let sign = if neg { FLAG_SIGN } else { 0 };
    sign | match (exp_zero, exp_max, frac) {
        (true, _, _) => FLAG_ZERO,
        (_, true, false) => FLAG_INF,
        (_, true, true) => FLAG_NAN,
        _ => 0,
    }
}

/// `WXMO` / `WXFM`: `xm := product` (Q60), exponents added, signs XORed into
/// `xf`. The class flags of both operands stay where `WXUP` / `WYUP` /
/// `WXYU` left them for the packing read.
fn write_product(d: &mut DcpState, product: u64) {
    d.xm = product;
    d.xe = exp_reg(exp_value(d.xe) + exp_value(d.ye) - MUL_EXP_BIAS);
    d.xf ^= d.yf & FLAG_SIGN;
}

/// `WXUC` / `WXIC`: `X = 2^52 + 2^32 + int`, `Y = 2^52 + 2^32` (exact:
/// |int| < 2^32 keeps X inside [2^52, 2^53)). `int` is the zero- or
/// sign-extended operand.
fn write_int_conversion(d: &mut DcpState, int: u64) {
    (d.xm, d.xe, d.xf) = unpack(CONV_BIAS.wrapping_add(int));
    (d.ym, d.ye, d.yf) = unpack(CONV_BIAS);
}

/// `WXDC` / `WXFC`: `Y = ±(2^52 + 2^32)` with the sign of the X operand
/// just written.
fn write_conversion_y(d: &mut DcpState) {
    (d.ym, d.ye, d.yf) = unpack(CONV_BIAS);
    d.yf |= d.xf & FLAG_SIGN;
}

/// Magnitude key for the ADD0 comparison: zero-flagged operands are the
/// smallest magnitude.
fn magnitude(m: u64, e: u16, flags: u8) -> (bool, i32, u64) {
    if flags & FLAG_ZERO != 0 {
        (false, 0, 0)
    } else {
        (true, exp_value(e), m)
    }
}

fn add0(d: &mut DcpState) {
    let x = magnitude(d.xm, d.xe, d.xf);
    let y = magnitude(d.ym, d.ye, d.yf);
    let order = match x.cmp(&y) {
        std::cmp::Ordering::Greater => STATUS_X_GT_Y,
        std::cmp::Ordering::Less => STATUS_X_LT_Y,
        std::cmp::Ordering::Equal => 0,
    };
    let shift = (exp_value(d.xe) - exp_value(d.ye)).unsigned_abs().min(63) as u16;
    d.status = (d.status & STATUS_ENGAGED) | order | shift;
}

/// Logical right shift that ORs every bit shifted out into bit 0.
fn shr_sticky(m: u64, s: u32) -> u64 {
    if s == 0 {
        m
    } else if s >= 64 {
        (m != 0) as u64
    } else {
        m >> s | (m & ((1 << s) - 1) != 0) as u64
    }
}

/// Whether ADD1 (`sub = false`) / SUB1 (`sub = true`) subtracts magnitudes.
fn effective_subtract(d: &DcpState, sub: bool) -> bool {
    ((d.xf ^ d.yf) & FLAG_SIGN != 0) != sub
}

/// ADD1 / SUB1: `xm := |L| ± |S| >> shift`, `xe := e(L)`, where L is the
/// larger magnitude per ADD0. Flags and status are untouched: the packing
/// read derives the result sign from them.
fn add1(d: &mut DcpState, sub: bool) {
    let mant = |m: u64, f: u8| if f & FLAG_ZERO != 0 { 0 } else { m };
    let x = (mant(d.xm, d.xf), d.xe);
    let y = (mant(d.ym, d.yf), d.ye);
    let (large, small) = if d.status & STATUS_X_LT_Y != 0 {
        (y, x)
    } else {
        (x, y)
    };
    let aligned = shr_sticky(small.0, (d.status & STATUS_SHIFT_MASK) as u32);
    d.xm = if effective_subtract(d, sub) {
        large.0.wrapping_sub(aligned)
    } else {
        large.0.wrapping_add(aligned)
    };
    d.xe = large.1;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rounding {
    NearestEven,
    Truncate,
}

/// NRDD / NRDF / NTDC / NRDC: normalise `xm` so the leading one is bit 62
/// (adjusting `xe`), then clear the `guard` low bits — rounding to nearest
/// even on them, or truncating. A zero mantissa is left alone.
fn normalise_round(d: &mut DcpState, guard: u32, rounding: Rounding) {
    if d.xm == 0 {
        return;
    }
    let mut e = exp_value(d.xe);
    let mut m = d.xm;
    if m >> 63 != 0 {
        m = shr_sticky(m, 1);
        e += 1;
    } else {
        let up = m.leading_zeros() - 1;
        m <<= up;
        e -= up as i32;
    }
    let half = 1u64 << (guard - 1);
    let rem = m & ((1 << guard) - 1);
    m &= !((1 << guard) - 1);
    let round_up = match rounding {
        Rounding::NearestEven => rem > half || (rem == half && m & (1 << guard) != 0),
        Rounding::Truncate => false,
    };
    if round_up {
        m += 1 << guard;
        if m >> 63 != 0 {
            m >>= 1;
            e += 1;
        }
    }
    d.xm = m;
    d.xe = exp_reg(e);
}

/// Signed comparison of X with Y from the ADD0 magnitude order and the
/// flags. `None` = unordered.
fn signed_order(d: &DcpState) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering::*;
    if (d.xf | d.yf) & FLAG_NAN != 0 {
        return None;
    }
    if d.xf & d.yf & FLAG_ZERO != 0 {
        return Some(Equal);
    }
    let x_neg = d.xf & FLAG_SIGN != 0;
    let y_neg = d.yf & FLAG_SIGN != 0;
    let mag = if d.status & STATUS_X_GT_Y != 0 {
        Greater
    } else if d.status & STATUS_X_LT_Y != 0 {
        Less
    } else {
        Equal
    };
    Some(match (x_neg, y_neg) {
        (false, true) => Greater,
        (true, false) => Less,
        (false, false) => mag,
        (true, true) => mag.reverse(),
    })
}

/// RCMP / PCMP 'processed status' (bits 27..0 read as zero, Inferred):
/// N (31) = engaged before this read — what `PCMP apsr_nzcv; bmi` tests;
/// Z (30) = equal; C (29) = X >= Y; V (28) = unordered. Z / C / V are fixed
/// by the SDK `__aeabi_dcmp*` / `__aeabi_cd{r}cmple` wrappers.
fn processed_status(d: &DcpState, engaged: bool) -> u32 {
    use std::cmp::Ordering::*;
    let n = (engaged as u32) << 31;
    n | match signed_order(d) {
        None => 1 << 28,
        Some(Equal) => 1 << 30 | 1 << 29,
        Some(Greater) => 1 << 29,
        Some(Less) => 0,
    }
}

/// RDDA / RDDS / RDFA / RDFS: pack X after ADD0, ADD1/SUB1 and NRDD/NRDF,
/// with the special-value processing for addition / subtraction.
fn pack_add(d: &DcpState, sub: bool, fmt: &Format) -> u64 {
    let x_neg = d.xf & FLAG_SIGN != 0;
    // Sign of the second operand as it enters the sum.
    let y_neg = (d.yf & FLAG_SIGN != 0) != sub;

    if (d.xf | d.yf) & FLAG_NAN != 0 {
        return fmt.nan;
    }
    match (d.xf & FLAG_INF != 0, d.yf & FLAG_INF != 0) {
        (true, true) if x_neg != y_neg => return fmt.nan,
        (true, _) => return fmt.signed(x_neg, fmt.inf()),
        (false, true) => return fmt.signed(y_neg, fmt.inf()),
        _ => {}
    }
    if d.xf & d.yf & FLAG_ZERO != 0 {
        // ±0 ± ±0: -0 only when both summands are -0 (RNE).
        return fmt.signed(x_neg && y_neg, 0);
    }
    if d.xm == 0 {
        // Exact cancellation: +0 under round-to-nearest.
        return 0;
    }
    let neg = if d.status & STATUS_X_GT_Y != 0 {
        x_neg
    } else if d.status & STATUS_X_LT_Y != 0 {
        y_neg
    } else {
        // Equal magnitudes that did not cancel: an effective addition.
        x_neg
    };
    fmt.finite(neg, d.xe, d.xm)
}

/// RDDM / RDFM: pack X after WXMO / WXFM and NRDD / NRDF. The sign is
/// already the XOR in `xf`; the operand classes are `xf` / `yf`.
fn pack_mul(d: &DcpState, fmt: &Format) -> u64 {
    let neg = d.xf & FLAG_SIGN != 0;
    let any = d.xf | d.yf;
    if any & FLAG_NAN != 0 || (any & FLAG_INF != 0 && any & FLAG_ZERO != 0) {
        fmt.nan
    } else if any & FLAG_INF != 0 {
        fmt.signed(neg, fmt.inf())
    } else if any & FLAG_ZERO != 0 || d.xm == 0 {
        fmt.signed(neg, 0)
    } else {
        fmt.finite(neg, d.xe, d.xm)
    }
}

/// RDDG / RDFG: pack X (format conversions) — specials from `xf` only.
fn pack_general(d: &DcpState, fmt: &Format) -> u64 {
    let neg = d.xf & FLAG_SIGN != 0;
    if d.xf & FLAG_NAN != 0 {
        fmt.nan
    } else if d.xf & FLAG_INF != 0 {
        fmt.signed(neg, fmt.inf())
    } else if d.xf & FLAG_ZERO != 0 || d.xm == 0 {
        fmt.signed(neg, 0)
    } else {
        fmt.finite(neg, d.xe, d.xm)
    }
}

/// The integer a conversion sequence left in X after NTDC / NRDC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConvResult {
    Nan,
    /// |value| ≥ 2^52 - 2^32 or ±Inf: saturates either way.
    Overflow {
        neg: bool,
    },
    Int {
        neg: bool,
        mag: u64,
    },
}

/// Decode X after `WX{D,F}C; ADD0; ADD1; NTDC/NRDC`: in range, `xe` is
/// [`CONV_EXP`] and `xm >> 10` is `2^52 + 2^32 + |int|`.
fn conversion_result(d: &DcpState) -> ConvResult {
    let neg = d.xf & FLAG_SIGN != 0;
    if d.xf & FLAG_NAN != 0 {
        return ConvResult::Nan;
    }
    if d.xf & FLAG_INF != 0 || d.xe != CONV_EXP || d.xm >> 62 != 1 {
        return ConvResult::Overflow { neg };
    }
    // Inside a canned sequence xm >> 10 >= CONV_BIAS's significand; any
    // other state saturates the subtraction instead of wrapping.
    let base = 1 << 52 | (CONV_BIAS & FRAC_MASK);
    ConvResult::Int {
        neg,
        mag: (d.xm >> F64.guard).saturating_sub(base),
    }
}

/// RDIC: signed 32-bit result ([`CONVERSION_NAN_POLICY`]).
fn read_int(d: &DcpState) -> i32 {
    match conversion_result(d) {
        ConvResult::Nan => 0,
        ConvResult::Overflow { neg: true } => i32::MIN,
        ConvResult::Overflow { neg: false } => i32::MAX,
        ConvResult::Int { neg: true, mag } => (mag.min(1 << 31) as i64).wrapping_neg() as i32,
        ConvResult::Int { neg: false, mag } => mag.min(i32::MAX as u64) as i32,
    }
}

/// RDUC: unsigned 32-bit result ([`CONVERSION_NAN_POLICY`]). Negative
/// values (even those truncating to 0) read 0.
fn read_uint(d: &DcpState) -> u32 {
    match conversion_result(d) {
        ConvResult::Nan
        | ConvResult::Overflow { neg: true }
        | ConvResult::Int { neg: true, .. } => 0,
        ConvResult::Overflow { neg: false } => u32::MAX,
        ConvResult::Int { neg: false, mag } => mag.min(u32::MAX as u64) as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::DcpOp::*;
    use super::*;
    use crate::cpu::coproc::build_request;
    use crate::cpu::decode::decode as decode_thumb;
    use crate::cpu::state::CpuState;
    use proptest::prelude::*;

    /// Mnemonic of a decoded instruction, in the SDK spelling.
    fn mnemonic(insn: DcpInsn) -> String {
        let name = match insn.op {
            Rxms(_) => "RXMS".to_string(),
            Ryms(_) => "RYMS".to_string(),
            op => format!("{op:?}").to_uppercase(),
        };
        if insn.peek {
            format!("P{}", &name[1..])
        } else {
            name
        }
    }

    fn decode_words(hw1: u16, hw2: u16) -> (u8, Option<DcpInsn>) {
        let insn = decode_thumb(hw1, Some(hw2)).unwrap();
        let (cp, req) = build_request(&CpuState::default(), &insn);
        (cp, decode(&req))
    }

    #[test]
    fn sdk_encoding_table_decodes_to_the_named_instruction() {
        for &(name, hw1, hw2) in SDK_ENCODINGS {
            let (cp, insn) = decode_words(hw1, hw2);
            assert_eq!(cp, 4, "{name}");
            let insn = insn.unwrap_or_else(|| panic!("{name} not decoded"));
            assert_eq!(mnemonic(insn), name);
            if let Rxms(s) | Ryms(s) = insn.op {
                assert_eq!(s, 3, "{name} shift field");
            }
        }
        // Every mnemonic (and P form) of the datasheet appears once (RXMS /
        // RYMS once each rather than once per shift value).
        let all = DcpOp::all();
        let reads = all.iter().filter(|op| op.is_read()).count() - 30;
        let others = all.iter().filter(|op| !op.is_read()).count();
        assert_eq!(SDK_ENCODINGS.len(), others + 2 * reads);
    }

    #[test]
    fn request_is_the_inverse_of_decode() {
        for op in DcpOp::all() {
            let forms: &[bool] = if op.is_read() {
                &[false, true]
            } else {
                &[false]
            };
            for &peek in forms {
                let insn = DcpInsn { op, peek };
                assert_eq!(decode(&insn.request(1, 2)), Some(insn));
            }
        }
    }

    #[test]
    fn only_the_listed_encodings_decode() {
        // Exhaustive over each request shape's field space.
        let mut n = 0;
        for two in [false, true] {
            for opc1 in 0..16u8 {
                for crm in 0..16u8 {
                    n += decode(&CoprocRequest::Mcrr {
                        two,
                        opc1,
                        crm,
                        lo: 0,
                        hi: 0,
                    })
                    .is_some() as usize;
                    n += decode(&CoprocRequest::Mrrc { two, opc1, crm }).is_some() as usize;
                    for crn in 0..16u8 {
                        for x in 0..8u8 {
                            if opc1 < 8 {
                                n += decode(&CoprocRequest::Mcr {
                                    two,
                                    opc1,
                                    crn,
                                    crm,
                                    opc2: x,
                                    value: 0,
                                })
                                .is_some() as usize;
                                n += decode(&CoprocRequest::Mrc {
                                    two,
                                    opc1,
                                    crn,
                                    crm,
                                    opc2: x,
                                })
                                .is_some() as usize;
                            }
                            for crd in 0..16u8 {
                                n += decode(&CoprocRequest::Cdp {
                                    two,
                                    opc1,
                                    crd,
                                    crn,
                                    crm,
                                    opc2: x,
                                })
                                .is_some() as usize;
                            }
                        }
                    }
                }
            }
        }
        // 17 MCRR + 10 CDP + (10 MRC + 44 MRRC) × {R, P}.
        assert_eq!(n, 17 + 10 + 2 * (10 + 44));
    }

    fn run(d: &mut DcpState, insn: DcpInsn, lo: u32, hi: u32) -> CoprocResponse {
        execute(d, &insn.request(lo, hi)).unwrap_or_else(|f| panic!("{insn:?}: {f:?}"))
    }

    fn write_x(d: &mut DcpState, v: f64) {
        let b = v.to_bits();
        run(d, DcpInsn::r(Wxup), b as u32, (b >> 32) as u32);
    }

    fn write_y(d: &mut DcpState, v: f64) {
        let b = v.to_bits();
        run(d, DcpInsn::r(Wyup), b as u32, (b >> 32) as u32);
    }

    fn pair(r: CoprocResponse) -> u64 {
        match r {
            CoprocResponse::Pair { lo, hi } => (hi as u64) << 32 | lo as u64,
            other => panic!("expected a pair, got {other:?}"),
        }
    }

    fn word(r: CoprocResponse) -> u32 {
        match r {
            CoprocResponse::Word(w) => w,
            other => panic!("expected a word, got {other:?}"),
        }
    }

    // ----- unpack ------------------------------------------------------

    #[test]
    fn wxup_unpacks_mantissa_exponent_and_flags() {
        let cases: &[(u64, u64, u16, u8)] = &[
            // bits, xm, xe, xf
            (1.0f64.to_bits(), 1 << 62, 0x3FF, 0),
            ((-1.5f64).to_bits(), 1 << 62 | 1 << 61, 0x3FF, FLAG_SIGN),
            (
                0x000F_FFFF_FFFF_FFFF | 0x7FE << 52,
                (u64::MAX >> 1) & !0x3FF,
                0x7FE,
                0,
            ),
            (0, 1 << 62, 0, FLAG_ZERO),
            (1 << 63, 1 << 62, 0, FLAG_SIGN | FLAG_ZERO),
            // Subnormal: flushed (classified zero); mantissa is still loaded.
            (
                0x8000_0000_0000_0001,
                1 << 62 | 1 << 10,
                0,
                FLAG_SIGN | FLAG_ZERO,
            ),
            (f64::INFINITY.to_bits(), 1 << 62, 0x7FF, FLAG_INF),
            (
                f64::NEG_INFINITY.to_bits(),
                1 << 62,
                0x7FF,
                FLAG_SIGN | FLAG_INF,
            ),
            (0x7FF0_0000_0000_0001, 1 << 62 | 1 << 10, 0x7FF, FLAG_NAN),
            (
                0xFFF8_0000_0000_0000,
                1 << 62 | 1 << 61,
                0x7FF,
                FLAG_SIGN | FLAG_NAN,
            ),
        ];
        for &(bits, xm, xe, xf) in cases {
            let mut d = DcpState::default();
            run(&mut d, DcpInsn::r(Wxup), bits as u32, (bits >> 32) as u32);
            assert_eq!((d.xm, d.xe, d.xf), (xm, xe, xf), "{bits:#018x}");
            let mut d = DcpState::default();
            run(&mut d, DcpInsn::r(Wyup), bits as u32, (bits >> 32) as u32);
            assert_eq!((d.ym, d.ye, d.yf), (xm, xe, xf), "Y {bits:#018x}");
            assert_eq!((d.xm, d.xe, d.xf), (0, 0, 0), "WYUP leaves X alone");
        }
    }

    // ----- engaged flag --------------------------------------------------

    #[test]
    fn engaged_transitions_follow_the_canned_sequence_roles() {
        // (instruction, engaged after it when it was clear, when it was set)
        let table: &[(DcpInsn, bool, bool)] = &[
            (DcpInsn::r(Wxup), true, true),
            (DcpInsn::r(Wyup), true, true),
            (DcpInsn::r(Wxmd), true, true),
            (DcpInsn::r(Wymd), true, true),
            (DcpInsn::r(Add0), true, true),
            (DcpInsn::r(Add1), true, true),
            (DcpInsn::r(Sub1), true, true),
            (DcpInsn::r(Nrdd), true, true),
            (DcpInsn::r(Wxyu), true, true),
            (DcpInsn::r(Wxms), true, true),
            (DcpInsn::r(Wxmo), true, true),
            (DcpInsn::r(Wxfm), true, true),
            (DcpInsn::r(Wxuc), true, true),
            (DcpInsn::r(Wxic), true, true),
            (DcpInsn::r(Wxdc), true, true),
            (DcpInsn::r(Wxfc), true, true),
            (DcpInsn::r(Nrdf), true, true),
            (DcpInsn::r(Ntdc), true, true),
            (DcpInsn::r(Nrdc), true, true),
            (DcpInsn::r(Rxms(0)), true, true),
            (DcpInsn::p(Rxms(0)), false, true),
            (DcpInsn::r(Ryms(0)), true, true),
            (DcpInsn::p(Ryms(0)), false, true),
            (DcpInsn::r(Rxyh), true, true),
            (DcpInsn::p(Rxyh), false, true),
            (DcpInsn::r(Rddm), false, false),
            (DcpInsn::p(Rddm), false, true),
            (DcpInsn::r(Rddg), false, false),
            (DcpInsn::p(Rddg), false, true),
            (DcpInsn::r(Rdfa), false, false),
            (DcpInsn::p(Rdfa), false, true),
            (DcpInsn::r(Rdfs), false, false),
            (DcpInsn::p(Rdfs), false, true),
            (DcpInsn::r(Rdfm), false, false),
            (DcpInsn::p(Rdfm), false, true),
            (DcpInsn::r(Rdfg), false, false),
            (DcpInsn::p(Rdfg), false, true),
            (DcpInsn::r(Rdic), false, false),
            (DcpInsn::p(Rdic), false, true),
            (DcpInsn::r(Rduc), false, false),
            (DcpInsn::p(Rduc), false, true),
            (DcpInsn::r(Init), false, false),
            (DcpInsn::r(Rdda), false, false),
            (DcpInsn::p(Rdda), false, true),
            (DcpInsn::r(Rdds), false, false),
            (DcpInsn::p(Rdds), false, true),
            (DcpInsn::r(Rcmp), false, false),
            (DcpInsn::p(Rcmp), false, true),
            (DcpInsn::r(Rxvd), false, false),
            (DcpInsn::p(Rxvd), false, true),
            (DcpInsn::r(Rymd), false, false),
            (DcpInsn::p(Rymd), false, true),
            // RXMD == PXMD, REFD == PEFD.
            (DcpInsn::r(Rxmd), false, true),
            (DcpInsn::p(Rxmd), false, true),
            (DcpInsn::r(Refd), false, true),
            (DcpInsn::p(Refd), false, true),
        ];
        for &(insn, from_clear, from_set) in table {
            for (start, expect) in [(false, from_clear), (true, from_set)] {
                let mut d = DcpState {
                    status: if start { STATUS_ENGAGED } else { 0 },
                    ..Default::default()
                };
                run(&mut d, insn, 0, 0);
                assert_eq!(d.engaged(), expect, "{insn:?} from engaged={start}");
            }
        }
        // WEFD loads engaged from the written status word, both ways.
        for (lo, expect) in [(1u32 << 22, true), (0, false)] {
            for start in [0, STATUS_ENGAGED] {
                let mut d = DcpState {
                    status: start,
                    ..Default::default()
                };
                run(&mut d, DcpInsn::r(Wefd), lo, 0);
                assert_eq!(d.engaged(), expect);
            }
        }
        // Mid-sequence reads outside the step-B scope are classified as setters.
        assert_eq!(Rxms(0).engaged_effect(), EngagedEffect::Set);
        assert_eq!(Rymr.engaged_effect(), EngagedEffect::Set);
        assert_eq!(Rddm.engaged_effect(), EngagedEffect::ClearUnlessPeek);
    }

    #[test]
    fn pcmp_reports_engaged_in_n() {
        // `PCMP apsr_nzcv; bmi save` in every SDK entry point.
        let mut d = DcpState::default();
        assert_eq!(word(run(&mut d, DcpInsn::p(Rcmp), 0, 0)) >> 31, 0);
        write_x(&mut d, 1.0);
        assert_eq!(word(run(&mut d, DcpInsn::p(Rcmp), 0, 0)) >> 31, 1);
        assert!(d.engaged(), "peek preserves");
        // runtime_init.c: "clear engaged flag via RCMP".
        assert_eq!(word(run(&mut d, DcpInsn::r(Rcmp), 0, 0)) >> 31, 1);
        assert!(!d.engaged());
        assert_eq!(word(run(&mut d, DcpInsn::p(Rcmp), 0, 0)) >> 31, 0);
    }

    // ----- save / restore -------------------------------------------------

    fn any_state() -> impl Strategy<Value = DcpState> {
        (
            any::<u64>(),
            any::<u64>(),
            0..=EXP_MASK,
            0..=EXP_MASK,
            0..16u8,
            0..16u8,
            0..=STATUS_MASK,
        )
            .prop_map(|(xm, ym, xe, ye, xf, yf, status)| DcpState {
                xm,
                ym,
                xe,
                ye,
                xf,
                yf,
                status,
            })
    }

    /// generic_save_state of double_aeabi_dcp.S (PXMD, PYMD, REFD).
    fn sdk_save(d: &mut DcpState) -> [u64; 3] {
        [
            pair(run(d, DcpInsn::p(Rxmd), 0, 0)),
            pair(run(d, DcpInsn::p(Rymd), 0, 0)),
            pair(run(d, DcpInsn::r(Refd), 0, 0)),
        ]
    }

    /// generic_restore_state (WXMD, WYMD, WEFD).
    fn sdk_restore(d: &mut DcpState, saved: [u64; 3]) {
        let [xm, ym, efd] = saved.map(|w| (w as u32, (w >> 32) as u32));
        run(d, DcpInsn::r(Wxmd), xm.0, xm.1);
        run(d, DcpInsn::r(Wymd), ym.0, ym.1);
        run(d, DcpInsn::r(Wefd), efd.0, efd.1);
    }

    proptest! {
        #[test]
        fn save_restore_round_trips_every_state(s in any_state(), junk in any_state()) {
            let mut d = s;
            let saved = sdk_save(&mut d);
            prop_assert_eq!(d, s, "the SDK save reads are all non-destructive");
            let mut other = junk;
            sdk_restore(&mut other, saved);
            prop_assert_eq!(other, s);
            // Save with the R forms too (RXMD == PXMD; RYMD clears engaged
            // but the restore brings it back).
            let mut d = s;
            let xm = pair(run(&mut d, DcpInsn::r(Rxmd), 0, 0));
            let efd = pair(run(&mut d, DcpInsn::r(Refd), 0, 0));
            let ym = pair(run(&mut d, DcpInsn::r(Rymd), 0, 0));
            prop_assert!(!d.engaged());
            let mut other = junk;
            sdk_restore(&mut other, [xm, ym, efd]);
            prop_assert_eq!(other, s);
        }
    }

    #[test]
    fn refd_layout() {
        let d = DcpState {
            xm: 0,
            ym: 0,
            xe: 0x2ABC,
            ye: 0x1234,
            xf: FLAG_SIGN | FLAG_NAN,
            yf: FLAG_ZERO,
            status: STATUS_ENGAGED | STATUS_X_LT_Y | 0x2A,
        };
        let (lo, hi) = d.refd();
        assert_eq!(lo, 0x9000_0000 | 0x1AA << 14 | 0x2ABC);
        assert_eq!(hi, 0x4000_0000 | 0x1234);
        // Bits outside the fields are ignored by WEFD.
        let mut e = DcpState::default();
        e.wefd(lo | 0x0F80_0000, hi | 0x0FFF_C000);
        assert_eq!(e, d);
    }

    #[test]
    fn init_zeroes_every_register() {
        let mut d = DcpState {
            xm: 1,
            ym: 2,
            xe: 3,
            ye: 4,
            xf: 5,
            yf: 6,
            status: STATUS_MASK,
        };
        run(&mut d, DcpInsn::r(Init), 0, 0);
        assert_eq!(d, DcpState::default());
    }

    // ----- compare / classify ---------------------------------------------

    #[test]
    fn add0_records_shift_and_magnitude_order() {
        let cases: &[(f64, f64, u16)] = &[
            (1.0, 1.0, 0),
            (-1.0, 1.0, 0),
            (4.0, 1.0, STATUS_X_GT_Y | 2),
            (1.0, -4.0, STATUS_X_LT_Y | 2),
            (1.5, 1.25, STATUS_X_GT_Y),
            (1.0, 1e300, STATUS_X_LT_Y | 63),
            // A zero operand is the smaller magnitude; the shift still comes
            // from the raw exponents (0 vs 26).
            (0.0, 1e-300, STATUS_X_LT_Y | 26),
            (-0.0, 0.0, 0),
        ];
        for &(x, y, status) in cases {
            let mut d = DcpState::default();
            write_x(&mut d, x);
            write_y(&mut d, y);
            run(&mut d, DcpInsn::r(Add0), 0, 0);
            assert_eq!(d.status, STATUS_ENGAGED | status, "{x} vs {y}");
        }
    }

    #[test]
    fn rcmp_processed_status_matches_the_aeabi_wrappers() {
        // N = engaged (1 inside the sequence), Z = equal, C = x >= y,
        // V = unordered — what __aeabi_dcmp{eq,lt,le,ge,gt,un} and
        // __aeabi_cd{r}cmple extract.
        const N: u32 = 1 << 31;
        const Z: u32 = 1 << 30;
        const C: u32 = 1 << 29;
        const V: u32 = 1 << 28;
        let nan = f64::NAN;
        let inf = f64::INFINITY;
        let cases: &[(f64, f64, u32)] = &[
            (1.0, 2.0, N),
            (2.0, 1.0, N | C),
            (2.0, 2.0, N | Z | C),
            (-1.0, -2.0, N | C),
            (-2.0, -1.0, N),
            (-1.0, 1.0, N),
            (1.0, -1.0, N | C),
            (0.0, -0.0, N | Z | C),
            (-0.0, 0.0, N | Z | C),
            (-0.0, 1.0, N),
            (0.0, -1.0, N | C),
            (5e-324, 0.0, N | Z | C), // subnormal flushed to zero
            (-5e-324, 0.0, N | Z | C),
            (inf, inf, N | Z | C),
            (-inf, inf, N),
            (inf, 1e308, N | C),
            (nan, 1.0, N | V),
            (1.0, nan, N | V),
            (nan, nan, N | V),
        ];
        for &(x, y, expect) in cases {
            let mut d = DcpState::default();
            write_x(&mut d, x);
            write_y(&mut d, y);
            run(&mut d, DcpInsn::r(Add0), 0, 0);
            assert_eq!(
                word(run(&mut d, DcpInsn::r(Rcmp), 0, 0)),
                expect,
                "{x} vs {y}"
            );
        }
    }

    #[test]
    fn rxvd_returns_x_flags_in_the_top_nibble() {
        let cases: &[(f64, u32)] = &[
            (1.0, 0x0),
            (-1.0, 0x8),
            (0.0, 0x4),
            (-0.0, 0xC),
            (-5e-324, 0xC),
            (f64::INFINITY, 0x2),
            (f64::NEG_INFINITY, 0xA),
            (f64::NAN, 0x1),
        ];
        for &(x, nibble) in cases {
            let mut d = DcpState::default();
            write_x(&mut d, x);
            let w = word(run(&mut d, DcpInsn::r(Rxvd), 0, 0));
            assert_eq!(w, nibble << 28 | DCP_VERSION_PLACEHOLDER, "{x}");
            assert!(!d.engaged(), "dclassify ends the sequence");
        }
    }

    // ----- add / sub datapath -------------------------------------------

    /// The SDK `dcp_dadd_m` / `dcp_dsub_m` sequence on the model.
    fn canned(x: f64, y: f64, sub: bool) -> u64 {
        let mut d = DcpState::default();
        write_x(&mut d, x);
        write_y(&mut d, y);
        run(&mut d, DcpInsn::r(Add0), 0, 0);
        run(&mut d, DcpInsn::r(if sub { Sub1 } else { Add1 }), 0, 0);
        run(&mut d, DcpInsn::r(Nrdd), 0, 0);
        let r = pair(run(&mut d, DcpInsn::r(if sub { Rdds } else { Rdda }), 0, 0));
        assert!(!d.engaged());
        r
    }

    #[test]
    fn dadd_dsub_targeted_vectors() {
        let inf = f64::INFINITY;
        let min_normal = f64::MIN_POSITIVE;
        let cases: &[(f64, f64, bool, u64)] = &[
            (1.0, 2.0, false, 3.0f64.to_bits()),
            (1.0, 2.0, true, (-1.0f64).to_bits()),
            (0.1, 0.2, false, (0.1f64 + 0.2).to_bits()),
            (1.0, 1.0, true, 0),
            (-1.0, -1.0, true, 0),
            (1.0, -1.0, false, 0),
            (0.0, 0.0, false, 0),
            (-0.0, -0.0, false, 1 << 63),
            (-0.0, 0.0, false, 0),
            (-0.0, 0.0, true, 1 << 63),
            (0.0, -0.0, true, 0),
            (-0.0, 5.0, false, 5.0f64.to_bits()),
            (5.0, -0.0, true, 5.0f64.to_bits()),
            (0.0, 5.0, true, (-5.0f64).to_bits()),
            (inf, 1.0, false, inf.to_bits()),
            (1.0, inf, true, (-inf).to_bits()),
            (inf, inf, false, inf.to_bits()),
            (inf, inf, true, DEFAULT_NAN),
            (inf, -inf, false, DEFAULT_NAN),
            (f64::NAN, 1.0, false, DEFAULT_NAN),
            (-f64::NAN, 1.0, true, DEFAULT_NAN),
            (1.0, -f64::NAN, false, DEFAULT_NAN),
            (f64::MAX, f64::MAX, false, inf.to_bits()),
            (-f64::MAX, f64::MAX, true, (-inf).to_bits()),
            // Subnormal result → flushed to a signed zero.
            (1.5 * min_normal, min_normal, true, 0),
            (-1.5 * min_normal, -min_normal, true, 1 << 63),
            // Subnormal operand → treated as zero.
            (5e-324, 0.0, false, 0),
            (-5e-324, -0.0, false, 1 << 63),
            (1.0, 5e-324, false, 1.0f64.to_bits()),
            // Halfway ties to even.
            (1.0, f64::EPSILON / 2.0, false, 1.0f64.to_bits()),
            (
                1.0 + f64::EPSILON,
                f64::EPSILON / 2.0,
                false,
                (1.0 + 2.0 * f64::EPSILON).to_bits(),
            ),
            // Far-apart operands: the sticky bit decides against the tie.
            (1.0, 1e-300, true, 1.0f64.to_bits()),
            (1.0, f64::EPSILON / 4.0, true, 1.0f64.to_bits()), // exact tie
            (
                1.0,
                f64::from_bits((f64::EPSILON / 4.0).to_bits() + 1),
                true,
                (1.0 - f64::EPSILON / 2.0).to_bits(),
            ),
            (
                1.0,
                f64::EPSILON / 4.0 + f64::EPSILON / 1024.0,
                true,
                (1.0 - f64::EPSILON / 2.0).to_bits(),
            ),
            (1.0, 1e-300, false, 1.0f64.to_bits()),
            // Carry-out (x ≈ 2) + sticky-only tie: the sticky bit shifted
            // out by NRDD's carry-out normalisation must survive.
            (
                f64::from_bits(0x3FFF_FFFF_FFFF_FFFF),
                f64::from_bits(0x3CD8_0000_0000_0001),
                false,
                0x4000_0000_0000_0003, // host f64 agrees (no FTZ/NaN involvement)
            ),
            (
                f64::from_bits(0x3FFF_FFFF_FFFF_FFFF),
                f64::from_bits(0x3D80_0100_0000_0001),
                false,
                0x4000_0000_0000_1001, // host f64 agrees (no FTZ/NaN involvement)
            ),
            (
                f64::from_bits(0x3FFF_FFFF_FFFF_FFFC),
                f64::from_bits(0x3D70_0100_0000_0001),
                false,
                0x4000_0000_0000_07FF, // host f64 agrees (no FTZ/NaN involvement)
            ),
        ];
        for &(x, y, sub, expect) in cases {
            assert_eq!(
                canned(x, y, sub),
                expect,
                "{x:e} {} {y:e}",
                if sub { "-" } else { "+" }
            );
        }
    }

    #[test]
    fn out_of_scope_instructions_fault_without_side_effects() {
        for op in DcpOp::all().into_iter().filter(|op| !op.is_implemented()) {
            let forms: &[bool] = if op.is_read() {
                &[false, true]
            } else {
                &[false]
            };
            for &peek in forms {
                let mut d = DcpState {
                    xm: 7,
                    status: STATUS_ENGAGED,
                    ..Default::default()
                };
                let before = d;
                assert_eq!(
                    execute(&mut d, &DcpInsn { op, peek }.request(1, 2)),
                    Err(DcpFault::Unimplemented),
                    "{op:?}"
                );
                assert_eq!(d, before);
            }
        }
        let mut d = DcpState::default();
        let mcr = CoprocRequest::Mcr {
            two: false,
            opc1: 0,
            crn: 1,
            crm: 0,
            opc2: 0,
            value: 3,
        };
        assert_eq!(execute(&mut d, &mcr), Err(DcpFault::Undefined));
        assert_eq!(d, DcpState::default());
    }

    // ----- step B: dmul ---------------------------------------------------

    /// The SDK `dcp_dmul_m` sequence on the model, the CPU part (RXMS /
    /// RYMS → 128-bit product split over WXMS / WXMO) done in Rust exactly
    /// as the macro's umull / umlal chain does.
    fn dmul(x: f64, y: f64) -> u64 {
        let mut d = DcpState::default();
        write_x(&mut d, x);
        write_y(&mut d, y);
        let a = pair(run(&mut d, DcpInsn::r(Rxms(0)), 0, 0));
        let c = pair(run(&mut d, DcpInsn::r(Ryms(0)), 0, 0));
        let p = a as u128 * c as u128;
        run(&mut d, DcpInsn::r(Wxms), p as u32, (p >> 32) as u32);
        run(&mut d, DcpInsn::r(Wxmo), (p >> 64) as u32, (p >> 96) as u32);
        run(&mut d, DcpInsn::r(Nrdd), 0, 0);
        let r = pair(run(&mut d, DcpInsn::r(Rddm), 0, 0));
        assert!(!d.engaged());
        r
    }

    #[test]
    fn rxms_ryms_s0_return_the_q62_mantissas() {
        let mut d = DcpState::default();
        write_x(&mut d, 1.5);
        write_y(&mut d, -1.25);
        assert_eq!(pair(run(&mut d, DcpInsn::r(Rxms(0)), 0, 0)), 3 << 61);
        assert_eq!(pair(run(&mut d, DcpInsn::p(Ryms(0)), 0, 0)), 5 << 60);
        assert!(d.engaged(), "mid-sequence reads keep the sequence engaged");
    }

    #[test]
    fn wxms_keeps_only_a_sticky_bit_and_wxmo_ors_it_in() {
        let mut d = DcpState {
            xm: u64::MAX,
            ..Default::default()
        };
        run(&mut d, DcpInsn::r(Wxms), 0, 0);
        assert_eq!(d.xm, 0);
        run(&mut d, DcpInsn::r(Wxms), 0, 0x8000_0000);
        assert_eq!(d.xm, 1);
        run(&mut d, DcpInsn::r(Wxms), 1, 0);
        assert_eq!(d.xm, 1);
        // X = 1.0, Y = -2.0 unpacked: WXMO adds exponents and XORs signs.
        let mut d = DcpState::default();
        write_x(&mut d, 1.0);
        write_y(&mut d, -2.0);
        run(&mut d, DcpInsn::r(Wxms), 7, 0);
        run(&mut d, DcpInsn::r(Wxmo), 0x10, 0x2000_0000);
        assert_eq!(d.xm, 0x2000_0000_0000_0011);
        assert_eq!(exp_value(d.xe), 0x3FF + 0x400 - MUL_EXP_BIAS);
        assert_eq!(d.xf, FLAG_SIGN);
        assert_eq!((d.yf, d.ye), (FLAG_SIGN, 0x400), "Y untouched");
        // WXFM writes without the sticky OR.
        run(&mut d, DcpInsn::r(Wxms), 1, 0);
        run(&mut d, DcpInsn::r(Wxfm), 0x10, 0);
        assert_eq!(d.xm, 0x10);
    }

    #[test]
    fn dmul_targeted_vectors() {
        let inf = f64::INFINITY;
        let min = f64::MIN_POSITIVE;
        let cases: &[(f64, f64, u64)] = &[
            (1.0, 1.0, 1.0f64.to_bits()),
            (3.0, -7.0, (-21.0f64).to_bits()),
            (0.1, 0.2, (0.1f64 * 0.2).to_bits()),
            (1.5, 1.5, 2.25f64.to_bits()),
            // Product mantissa in [2, 4): normalised down one more step.
            (
                1.9999999999999998,
                1.9999999999999998,
                (1.9999999999999998f64 * 1.9999999999999998).to_bits(),
            ),
            // Ties: (1 + 2^-52)(1 + 2^-52) = 1 + 2^-51 + 2^-104 (sticky decides).
            (
                1.0 + f64::EPSILON,
                1.0 + f64::EPSILON,
                ((1.0 + f64::EPSILON) * (1.0 + f64::EPSILON)).to_bits(),
            ),
            // Exactly halfway: (1 + 2^-52) × (1 + 2^-1) has 54 significant bits.
            (
                1.0 + f64::EPSILON,
                1.5,
                ((1.0 + f64::EPSILON) * 1.5).to_bits(),
            ),
            (
                1.0 + 3.0 * f64::EPSILON,
                1.5,
                ((1.0 + 3.0 * f64::EPSILON) * 1.5).to_bits(),
            ),
            (-0.0, 5.0, 1 << 63),
            (-0.0, -5.0, 0),
            (0.0, inf, DEFAULT_NAN),
            (-inf, 0.0, DEFAULT_NAN),
            (-inf, -2.0, inf.to_bits()),
            (inf, -1e-300, (-inf).to_bits()),
            (f64::NAN, 1.0, DEFAULT_NAN),
            (1.0, -f64::NAN, DEFAULT_NAN),
            (f64::NAN, 0.0, DEFAULT_NAN),
            (f64::MAX, 2.0, inf.to_bits()),
            (-f64::MAX, f64::MAX, (-inf).to_bits()),
            // Underflow: subnormal results flush to a signed zero.
            (min, 0.5, 0),
            (-min, 0.75, 1 << 63),
            (min, 1.0, min.to_bits()),
            (2.0 * min, 0.5, min.to_bits()),
            // (2 - 2^-51)·2^-1022 × (1 + 2^-52)/2 = (1 - 2^-104)·2^-1022
            // rounds up to the smallest normal (tininess after rounding) ...
            (
                f64::from_bits(0x001F_FFFF_FFFF_FFFE),
                0.5 + f64::EPSILON / 2.0,
                min.to_bits(),
            ),
            // ... while the exact (1 - 2^-53)·2^-1022 flushes.
            (f64::from_bits(0x001F_FFFF_FFFF_FFFF), 0.5, 0),
            // Subnormal operand: treated as zero.
            (5e-324, 1e300, 0),
            (-5e-324, 1e300, 1 << 63),
        ];
        for &(x, y, expect) in cases {
            assert_eq!(dmul(x, y), expect, "{x:e} * {y:e}");
            assert_eq!(dmul(y, x), expect, "{y:e} * {x:e}");
        }
    }

    // ----- step B: conversions ------------------------------------------

    fn to_double(insn: DcpOp, v: u32) -> u64 {
        let mut d = DcpState::default();
        run(&mut d, DcpInsn::r(insn), v, v);
        run(&mut d, DcpInsn::r(Add0), 0, 0);
        run(&mut d, DcpInsn::r(Sub1), 0, 0);
        run(&mut d, DcpInsn::r(Nrdd), 0, 0);
        pair(run(&mut d, DcpInsn::r(Rdds), 0, 0))
    }

    fn to_float(insn: DcpOp, v: u32) -> u32 {
        let mut d = DcpState::default();
        run(&mut d, DcpInsn::r(insn), v, v);
        run(&mut d, DcpInsn::r(Add0), 0, 0);
        run(&mut d, DcpInsn::r(Sub1), 0, 0);
        run(&mut d, DcpInsn::r(Nrdf), 0, 0);
        word(run(&mut d, DcpInsn::r(Rdfs), 0, 0))
    }

    #[test]
    fn int_to_double_and_float() {
        for i in [
            0i32,
            1,
            -1,
            2,
            -3,
            12345,
            0x7FFF_FFFF,
            i32::MIN,
            i32::MIN + 1,
            0x0100_0001,
            -0x0100_0001,
            0x0100_0003,
            0x7FFF_FFC0,
            0x7FFF_FF80,
        ] {
            assert_eq!(to_double(Wxic, i as u32), (i as f64).to_bits(), "i2d {i}");
            assert_eq!(to_float(Wxic, i as u32), (i as f32).to_bits(), "i2f {i}");
        }
        for u in [
            0u32,
            1,
            0x8000_0000,
            u32::MAX,
            0x0100_0001,
            0xFFFF_FF80,
            0xFFFF_FF7F,
        ] {
            assert_eq!(to_double(Wxuc, u), (u as f64).to_bits(), "u2d {u}");
            assert_eq!(to_float(Wxuc, u), (u as f32).to_bits(), "u2f {u}");
        }
    }

    /// `WXDC` / `WXFC; ADD0; ADD1; NTDC|NRDC; RDIC|RDUC`.
    fn to_int(write: DcpOp, lo: u32, hi: u32, round: bool) -> (u32, u32) {
        let mut out = [0; 2];
        for (k, read) in [Rdic, Rduc].into_iter().enumerate() {
            let mut d = DcpState::default();
            run(&mut d, DcpInsn::r(write), lo, hi);
            run(&mut d, DcpInsn::r(Add0), 0, 0);
            run(&mut d, DcpInsn::r(Add1), 0, 0);
            run(&mut d, DcpInsn::r(if round { Nrdc } else { Ntdc }), 0, 0);
            out[k] = word(run(&mut d, DcpInsn::r(read), 0, 0));
            assert!(!d.engaged());
        }
        (out[0], out[1])
    }

    #[test]
    fn double_and_float_to_int() {
        let cases: &[f64] = &[
            0.0,
            -0.0,
            0.3,
            -0.3,
            0.5,
            -0.5,
            1.5,
            -1.5,
            2.5,
            -2.5,
            3.7,
            -3.7,
            1e-300,
            5e-324,
            -5e-324,
            12345.5,
            2147483647.0,
            2147483647.4,
            2147483647.5,
            2147483648.0,
            -2147483648.0,
            -2147483648.5,
            -2147483649.0,
            4294967295.0,
            4294967295.5,
            4294967296.0,
            4503599627370495.5,
            4503599627370496.0,
            9007199254740991.0,
            1e300,
            -1e300,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            -f64::NAN,
        ];
        let flush = |v: f64| if v.is_subnormal() { 0.0 } else { v };
        for &v in cases {
            let b = v.to_bits();
            let x = flush(v);
            assert_eq!(
                to_int(Wxdc, b as u32, (b >> 32) as u32, false),
                (x as i32 as u32, x as u32),
                "d2i trunc {v:e}"
            );
            let r = x.round_ties_even();
            assert_eq!(
                to_int(Wxdc, b as u32, (b >> 32) as u32, true),
                (r as i32 as u32, r as u32),
                "d2i round {v:e}"
            );
            let f = v as f32;
            let xf = if f.is_subnormal() { 0.0 } else { f };
            let fb = f.to_bits();
            assert_eq!(
                to_int(Wxfc, fb, fb, false),
                (xf as i32 as u32, xf as u32),
                "f2i trunc {f:e}"
            );
            let r = xf.round_ties_even();
            assert_eq!(
                to_int(Wxfc, fb, fb, true),
                (r as i32 as u32, r as u32),
                "f2i round {f:e}"
            );
        }
    }

    #[test]
    fn float_double_conversions() {
        let f2d = |f: f32| {
            let mut d = DcpState::default();
            run(&mut d, DcpInsn::r(Wxyu), f.to_bits(), f.to_bits());
            run(&mut d, DcpInsn::r(Nrdd), 0, 0);
            pair(run(&mut d, DcpInsn::r(Rddg), 0, 0))
        };
        let d2f = |v: f64| {
            let mut d = DcpState::default();
            write_x(&mut d, v);
            run(&mut d, DcpInsn::r(Nrdf), 0, 0);
            word(run(&mut d, DcpInsn::r(Rdfg), 0, 0))
        };
        for f in [
            1.0f32,
            -1.5,
            0.1,
            f32::MAX,
            f32::MIN_POSITIVE,
            -f32::MIN_POSITIVE,
            f32::INFINITY,
            f32::NEG_INFINITY,
            0.0,
            -0.0,
        ] {
            assert_eq!(f2d(f), (f as f64).to_bits(), "f2d {f:e}");
        }
        assert_eq!(f2d(1e-45), 0, "subnormal input flushed");
        assert_eq!(f2d(-1e-45), 1 << 63);
        assert_eq!(f2d(f32::NAN), DEFAULT_NAN);
        assert_eq!(f2d(f32::from_bits(0xFF80_0001)), DEFAULT_NAN);
        for v in [
            1.0f64,
            -1.5,
            0.1,
            1e30,
            -1e-30,
            3.4028234663852886e38,
            f64::INFINITY,
            -0.0,
        ] {
            assert_eq!(d2f(v), (v as f32).to_bits(), "d2f {v:e}");
        }
        // Ties to even at 24 bits; overflow; FTZ (also after rounding).
        assert_eq!(d2f(1.0 + f32::EPSILON as f64 / 2.0), 1.0f32.to_bits());
        assert_eq!(
            d2f(1.0 + 1.5 * f32::EPSILON as f64),
            (1.0 + 2.0 * f32::EPSILON).to_bits()
        );
        assert_eq!(d2f(3.4028235677973366e38), f32::INFINITY.to_bits());
        assert_eq!(d2f(1e300), f32::INFINITY.to_bits());
        assert_eq!(d2f(-1e-300), 1 << 31);
        assert_eq!(d2f(f32::MIN_POSITIVE as f64 * 0.75), 0);
        assert_eq!(
            d2f(f32::MIN_POSITIVE as f64 * (1.0 - f32::EPSILON as f64 / 4.0)),
            f32::MIN_POSITIVE.to_bits(),
            "rounds up to the smallest normal"
        );
        assert_eq!(d2f(f64::NAN), DEFAULT_NAN_F32);
    }

    // ----- step B: single precision ---------------------------------------

    #[test]
    fn wxyu_unpacks_two_floats_onto_the_double_exponent_scale() {
        let mut d = DcpState::default();
        run(
            &mut d,
            DcpInsn::r(Wxyu),
            (-1.5f32).to_bits(),
            f32::INFINITY.to_bits(),
        );
        assert_eq!((d.xm, d.xe, d.xf), (3 << 61, 0x3FF, FLAG_SIGN));
        assert_eq!((d.ym, d.ye, d.yf), (1 << 62, 0xFF + F32_REBIAS, FLAG_INF));
        run(&mut d, DcpInsn::r(Wxyu), 1, 0x7F80_0001);
        assert_eq!((d.xm, d.xf), (1 << 62 | 1 << 39, FLAG_ZERO));
        assert_eq!(d.yf, FLAG_NAN);
        // RXYH: lo = xm[63:32], hi = ym[63:32] (fmul / fdiv operand order).
        run(
            &mut d,
            DcpInsn::r(Wxyu),
            1.5f32.to_bits(),
            1.25f32.to_bits(),
        );
        assert_eq!(
            run(&mut d, DcpInsn::r(Rxyh), 0, 0),
            CoprocResponse::Pair {
                lo: 0x6000_0000,
                hi: 0x5000_0000
            }
        );
    }

    fn fbin(op: &str, x: f32, y: f32) -> u32 {
        let mut d = DcpState::default();
        run(&mut d, DcpInsn::r(Wxyu), x.to_bits(), y.to_bits());
        let r = match op {
            "+" | "-" => {
                run(&mut d, DcpInsn::r(Add0), 0, 0);
                run(
                    &mut d,
                    DcpInsn::r(if op == "+" { Add1 } else { Sub1 }),
                    0,
                    0,
                );
                run(&mut d, DcpInsn::r(Nrdf), 0, 0);
                run(
                    &mut d,
                    DcpInsn::r(if op == "+" { Rdfa } else { Rdfs }),
                    0,
                    0,
                )
            }
            _ => {
                let p = pair(run(&mut d, DcpInsn::r(Rxyh), 0, 0));
                let prod = (p as u32 as u64) * (p >> 32);
                run(&mut d, DcpInsn::r(Wxfm), prod as u32, (prod >> 32) as u32);
                run(&mut d, DcpInsn::r(Nrdf), 0, 0);
                run(&mut d, DcpInsn::r(Rdfm), 0, 0)
            }
        };
        assert!(!d.engaged());
        word(r)
    }

    #[test]
    fn single_precision_targeted_vectors() {
        let inf = f32::INFINITY;
        let nan = DEFAULT_NAN_F32;
        let cases: &[(&str, f32, f32, u32)] = &[
            ("+", 1.0, 2.0, 3.0f32.to_bits()),
            ("-", 1.0, 2.0, (-1.0f32).to_bits()),
            ("+", 0.1, 0.2, (0.1f32 + 0.2).to_bits()),
            ("-", 1.0, 1.0, 0),
            ("+", -0.0, -0.0, 1 << 31),
            ("-", -0.0, 0.0, 1 << 31),
            ("+", inf, -inf, nan),
            ("-", 1.0, inf, (-inf).to_bits()),
            ("+", f32::MAX, f32::MAX, inf.to_bits()),
            ("+", 1.0, f32::EPSILON / 2.0, 1.0f32.to_bits()),
            (
                "+",
                1.0 + f32::EPSILON,
                f32::EPSILON / 2.0,
                (1.0 + 2.0 * f32::EPSILON).to_bits(),
            ),
            ("-", 1.0, 1e-30, 1.0f32.to_bits()),
            ("-", 1.5 * f32::MIN_POSITIVE, f32::MIN_POSITIVE, 0),
            ("+", 1e-45, 0.0, 0),
            ("*", 3.0, -7.0, (-21.0f32).to_bits()),
            ("*", 0.1, 0.2, (0.1f32 * 0.2).to_bits()),
            (
                "*",
                1.0 + f32::EPSILON,
                1.5,
                ((1.0 + f32::EPSILON) * 1.5).to_bits(),
            ),
            ("*", f32::MAX, 2.0, inf.to_bits()),
            ("*", f32::MIN_POSITIVE, 0.5, 0),
            ("*", -f32::MIN_POSITIVE, 0.5, 1 << 31),
            ("*", 0.0, inf, nan),
            ("*", -inf, 2.0, (-inf).to_bits()),
            ("*", f32::NAN, 1.0, nan),
            ("*", -0.0, 3.0, 1 << 31),
        ];
        for &(op, x, y, expect) in cases {
            assert_eq!(fbin(op, x, y), expect, "{x:e} {op} {y:e}");
        }
    }

    #[test]
    fn fxprod_gives_the_exact_double_product_of_two_floats() {
        // dcp_fxprod_m: WXYU; RXYH; umull; WXMO; NRDD; RDDM.
        for (x, y) in [
            (1.0f32, 1.0f32),
            (0.1, -0.3),
            (f32::MAX, f32::MAX),
            (1e-30, 1e-30),
        ] {
            let mut d = DcpState::default();
            run(&mut d, DcpInsn::r(Wxyu), x.to_bits(), y.to_bits());
            let p = pair(run(&mut d, DcpInsn::r(Rxyh), 0, 0));
            let prod = (p as u32 as u64) * (p >> 32);
            run(&mut d, DcpInsn::r(Wxmo), prod as u32, (prod >> 32) as u32);
            run(&mut d, DcpInsn::r(Nrdd), 0, 0);
            let r = pair(run(&mut d, DcpInsn::r(Rddm), 0, 0));
            assert_eq!(r, (x as f64 * y as f64).to_bits(), "{x:e} * {y:e}");
        }
    }

    #[test]
    fn fcmp_and_fclassify_use_the_double_datapath() {
        let cases: &[(f32, f32, u32)] = &[
            (1.0, 2.0, 0b1000),
            (2.0, 1.0, 0b1010),
            (-0.0, 0.0, 0b1110),
            (f32::INFINITY, f32::MAX, 0b1010),
            (1e-45, 0.0, 0b1110),
            (f32::NAN, 1.0, 0b1001),
        ];
        for &(x, y, nzcv) in cases {
            let mut d = DcpState::default();
            run(&mut d, DcpInsn::r(Wxyu), x.to_bits(), y.to_bits());
            run(&mut d, DcpInsn::r(Add0), 0, 0);
            assert_eq!(
                word(run(&mut d, DcpInsn::r(Rcmp), 0, 0)),
                nzcv << 28,
                "{x} vs {y}"
            );
        }
        let mut d = DcpState::default();
        run(
            &mut d,
            DcpInsn::r(Wxyu),
            (-f32::INFINITY).to_bits(),
            (-f32::INFINITY).to_bits(),
        );
        assert_eq!(word(run(&mut d, DcpInsn::r(Rxvd), 0, 0)) >> 28, 0xA);
    }

    // ----- robustness -----------------------------------------------------

    proptest! {
        /// Every implemented instruction is total on arbitrary architected
        /// state (WEFD / WXMD can load anything): no panic, no overflow.
        #[test]
        fn implemented_instructions_never_panic(s in any_state(), lo in any::<u32>(), hi in any::<u32>()) {
            for op in DcpOp::all().into_iter().filter(|op| op.is_implemented()) {
                for peek in [false, true] {
                    if peek && !op.is_read() {
                        continue;
                    }
                    let mut d = s;
                    let insn = DcpInsn { op, peek };
                    prop_assert!(execute(&mut d, &insn.request(lo, hi)).is_ok());
                }
            }
        }
    }
}
