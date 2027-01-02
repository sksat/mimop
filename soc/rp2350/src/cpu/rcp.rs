//! RP2350 redundancy coprocessor (RCP, CP7).
//!
//! Source of truth: RP2350 datasheet §3.6.3 (instruction validation
//! §3.6.3.3, canary formula §3.6.3.5, PRNG §3.6.3.6, instruction listing
//! §3.6.3.7) and pico-sdk `hardware/rcp.h` / `pico_crt0/crt0.S`.
//!
//! # State and where it lives
//!
//! Each Cortex-M33 has its own RCP instance ([`RcpCoreState`]: 64-bit salt
//! and valid flag, 8-bit sequence counter, 24-bit PRNG state). Core 0's
//! coprocessor port writes the salt of *both* instances (`rcp_salt_core0` /
//! `rcp_salt_core1`), so the state cannot live in the per-core `CpuState`
//! alone. [`Rcp`] holds both instances and is owned by `Rp2350System`; the
//! system hands the executing core an [`RcpPort`] (`&mut Rcp` + the
//! executing core id) through the explicit coprocessor side-band context
//! (`coproc::CoprocPorts`, passed to `execute_one_with_coproc`). The borrow
//! split is trivially sound: `rcp` is a separate field from `core0` /
//! `core1` and the bus peripherals. `SystemBus` was not used for this
//! because the RCP is not memory mapped — adding an MMIO window for it
//! would make it visible to loads/stores, which silicon does not do.
//!
//! A CPU harness without a system (`execute_one` on a bare bus) has no RCP
//! attached; CP7 then keeps the silent-stub behaviour (see
//! `coproc::dispatch`).
//!
//! # Execution order for every CP7 instruction
//!
//! 1. CPACR gate (in `coproc::execute`, before this module): CP7 denied →
//!    `NoCoprocessor`, even with the salt invalid.
//! 2. Validation + listing ([`RcpOp::decode`]): any encoding that is not
//!    one of the listed instructions (with the listed opc2 / CRn / CRm /
//!    parity) is an RCP fault ([`RcpFaultKind::InvalidInstruction`]).
//!    Non-secure code takes another path ([`execute_non_secure`]).
//! 3. Salt gate: with the executing core's salt invalid only
//!    `rcp_canary_status` and the salt writes run; everything else is
//!    [`RcpFaultKind::SaltUninitialized`].
//! 4. The operation itself (assertions may fault).
//! 5. PRNG step (see below).
//!
//! # Parity rule: datasheet prose vs. listing
//!
//! §3.6.3.3 says "the number of 1 bits in Opc1, plus the parity bit, must
//! be an even number", but every encoding in the §3.6.3.7 listing (and in
//! `hardware/rcp.h`) has an **odd** sum, e.g. `rcp_canary_status` is
//! `mrc p7, #1, ..., #0` (1 + 0) and `rcp_salt_core0` is `mcrr p7, #8, ...,
//! c0` (1 + 0). The emulator accepts exactly the listed encodings, which
//! implies odd parity; [`parity_ok`] encodes the observed (odd) rule and a
//! test pins that the whole listing satisfies it.
//!
//! # PRNG (§3.6.3.6)
//!
//! Four LFSRs over the 24-bit state (seeded from salt[63:40] by the salt
//! write); output byte = XOR of six state bits ^ majority-3 of three others.
//! The state advances "each time a random number is generated": once per
//! executed delayed (non-`2`) RCP instruction and once per
//! `rcp_random_byte` (which never delays, in either form). Modelling
//! choices (HIL-unverified):
//! * [`PRNG_OUTPUT_BEFORE_STEP`]: `rcp_random_byte` returns the output of
//!   the state *before* the step, then the state advances.
//! * Only instructions that complete (pass validation, the salt gate and
//!   their assertion) step the PRNG; the executing core's salt must have
//!   been valid when the instruction issued (so the `rcp_salt_core0` write
//!   that validates core 0 does not step, it seeds).
//! * The system retries a delayed opcode until the countdown expires.
//!
//! # Faults
//!
//! Silicon asserts NMI on both cores and stalls further RCP instructions.
//! The executor surfaces `CpuError::CoprocessorFault { kind }`; the faulting
//! instruction does not retire (PC not advanced, no register writeback, no
//! RCP state change). Under `FaultPolicy::Deliver` the
//! system latches [`Rcp::fault`] and pends NMI on both cores; the NMI
//! handler then runs (stacked PC = the faulting RCP instruction). Any RCP
//! instruction executed after that — including the faulting one when the
//! handler returns, and the bootrom-style `rcp_panic` NMI handler — stalls
//! the port ([`RcpFaultKind::PortStalled`]). The core stays at that
//! instruction until a warm reset while the rest of the chip runs on. Once
//! both cores stall and no watchdog runs, the system reports a "RCP port
//! stalled" halt.
//! Under `FaultPolicy::HaltBeforeDelivery` every RCP fault halts as before.
//!
//! # Modelling choice
//!
//! * A salt write executed on core 1 is treated as an RCP fault
//!   ([`RcpFaultKind::SaltWriteFromCore1`]) — the datasheet only says core
//!   0's port writes the salts; HIL-unverified.

use super::coproc::{CoprocRequest, CoprocResponse};

/// 32-bit boolean TRUE pattern (datasheet §3.6.3.7.3, `RCP_MASK_TRUE`).
pub const RCP_TRUE: u32 = 0xa500_a500;
/// 32-bit boolean FALSE pattern (`RCP_MASK_FALSE`).
pub const RCP_FALSE: u32 = 0x00c3_00c3;
/// XOR difference asserted by `rcp_ivalid` (`RCP_MASK_INTXOR`).
pub const RCP_INTXOR: u32 = 0x9600_9600;

/// Whether `rcp_random_byte` returns the output of the PRNG state before
/// the step (`true`) or after it (`false`). The datasheet does not say;
/// output-then-advance is the usual registered-LFSR shape. HIL-unverified.
pub const PRNG_OUTPUT_BEFORE_STEP: bool = true;

/// Why the RCP raised a fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RcpFaultKind {
    /// Retry before retirement. Never raises NMI.
    Wait(u8),
    /// `rcp_panic`.
    Panic,
    /// Encoding fails §3.6.3.3 validation or is not in the listing.
    InvalidInstruction,
    /// Non-status, non-salt-write instruction with the executing core's
    /// salt invalid.
    SaltUninitialized,
    /// Salt write to an already-valid salt register.
    SaltAlreadyValid,
    /// Salt write issued on core 1 (only core 0's port writes salts;
    /// modelling choice, HIL-unverified).
    SaltWriteFromCore1,
    /// `rcp_canary_check` value does not match the canary for its tag.
    CanaryMismatch,
    /// A boolean operand is neither TRUE nor FALSE (poison).
    BoolInvalid,
    /// A valid boolean (or pair) was asserted true but is not.
    BoolNotTrue,
    /// A valid boolean was asserted false but is not.
    BoolNotFalse,
    /// `rcp_ivalid`: `Rt ^ Rt2 != 0x96009600`.
    IntegerInvalid,
    /// `rcp_iequal`: `Rt != Rt2`.
    IntegerMismatch,
    /// `rcp_count_check`: tag does not match the sequence counter.
    CountMismatch,
    /// Any RCP instruction after an RCP fault was latched ([`Rcp::fault`]):
    /// the coprocessor port stalls until a warm reset (datasheet §3.6.3).
    PortStalled,
}

/// [`Rcp::until`] of a core whose port has stalled.
pub const STALLED: u64 = u64::MAX;

/// One core's RCP instance.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct RcpCoreState {
    /// 64-bit salt (meaningful only while `salt_valid`).
    pub salt: u64,
    pub salt_valid: bool,
    /// 8-bit sequence counter (`rcp_count_set` / `rcp_count_check`).
    pub count: u8,
    /// 24-bit delay PRNG state (initialised from salt[63:40]).
    pub prng: u32,
}

/// Both cores' RCP instances. Reset (= construction) leaves both salts
/// invalid, counters 0 and PRNG state 0.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Rcp {
    pub cores: [RcpCoreState; 2],
    pub until: [u64; 2],
    /// First RCP fault, latched by the system when it delivers the fault
    /// as NMI on both cores. While set, every RCP
    /// instruction on either core returns [`RcpFaultKind::PortStalled`]
    /// (the two instances are linked; the stall lasts until reset).
    pub fault: Option<RcpFaultKind>,
}

/// The RCP as seen by one executing core.
pub struct RcpPort<'a> {
    pub rcp: &'a mut Rcp,
    /// Executing core (0 or 1) for buses without a core context. The dual
    /// quiet loop shares one port between both cores and leaves this at 0,
    /// so CP7 dispatch must prefer `BusAccessor::core_id(ctx)` and call
    /// [`execute_on`]; [`execute`] is only correct for single-core callers.
    pub core_id: usize,
}

/// 32-bit stack canary for `tag` (§3.6.3.5). Implemented in the shape of
/// the datasheet C snippet (with its missing `|` restored); the tests check
/// it against the per-byte prose definition.
pub fn canary(salt: u64, tag: u8) -> u32 {
    let tag = tag as u32;
    let tag_expanded = tag | ((!tag & 0xff) << 8) | (tag << 16);
    let masked = tag_expanded & (0x00ff_0000 | ((salt >> 24) as u32 & 0x0000_ffff));
    ((masked ^ salt as u32) & 0x00ff_ffff) << 8
}

/// Sub-LFSRs of the 24-bit PRNG state: (lsb position, width, taps).
const LFSRS: [(u32, u32, u32); 4] = [(20, 4, 0xc), (15, 5, 0x14), (8, 7, 0x60), (0, 8, 0xb4)];

/// One LFSR update: shift the XOR-reduction of `state & taps` into the LSB;
/// an all-zero register shifts in 1.
pub fn lfsr_step(state: u32, width: u32, taps: u32) -> u32 {
    let mask = (1u32 << width) - 1;
    let state = state & mask;
    let feedback = if state == 0 {
        1
    } else {
        (state & taps).count_ones() & 1
    };
    ((state << 1) | feedback) & mask
}

/// Advance the 24-bit PRNG state once (all four LFSRs step together).
pub fn prng_step(state: u32) -> u32 {
    LFSRS.iter().fold(0, |acc, &(lsb, width, taps)| {
        acc | lfsr_step(state >> lsb, width, taps) << lsb
    })
}

/// (XOR taps, majority-3 taps) for output bits 7..=0 (§3.6.3.6 table).
const OUTPUT_TAPS: [([u8; 6], [u8; 3]); 8] = [
    ([7, 17, 6, 16, 13, 8], [9, 12, 21]),  // bit 7
    ([14, 21, 19, 6, 16, 13], [4, 14, 6]), // bit 6
    ([7, 5, 2, 18, 11, 1], [18, 14, 7]),   // bit 5
    ([4, 19, 17, 0, 18, 7], [18, 11, 3]),  // bit 4
    ([23, 12, 7, 16, 14, 5], [17, 3, 15]), // bit 3
    ([15, 13, 20, 21, 8, 12], [7, 22, 9]), // bit 2
    ([4, 16, 11, 18, 9, 6], [14, 21, 16]), // bit 1
    ([11, 3, 4, 19, 10, 14], [1, 2, 9]),   // bit 0
];

/// Nonlinear 8-bit output of the 24-bit PRNG state.
pub fn prng_output(state: u32) -> u8 {
    let bit = |n: u8| (state >> n) & 1;
    OUTPUT_TAPS
        .iter()
        .enumerate()
        .fold(0u8, |acc, (row, (xor, maj))| {
            let x = xor.iter().fold(0, |a, &n| a ^ bit(n));
            let m = (bit(maj[0]) + bit(maj[1]) + bit(maj[2]) >= 2) as u32;
            acc | (((x ^ m) as u8) << (7 - row))
        })
}

/// A listed RCP instruction (§3.6.3.7), operand values not yet bound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RcpOp {
    /// `mcrr p7, #8, Rt, Rt2, c0/c1` — `core` is the target salt.
    Salt { core: usize },
    /// `mrc p7, #1, Rt, c0, c0, #0`.
    CanaryStatus,
    /// `mrc p7, #0, Rt, CRn, CRm, #1`.
    CanaryGet { tag: u8 },
    /// `mcr p7, #0, Rt, CRn, CRm, #1`.
    CanaryCheck { tag: u8 },
    /// `mcr p7, #1, Rt, c0, c0, #0`.
    BValid,
    /// `mcr p7, #2, Rt, c0, c0, #0`.
    BTrue,
    /// `mcr p7, #3, Rt, c0, c0, #1`.
    BFalse,
    /// `mcrr p7, #0, Rt, Rt2, c8`.
    B2Valid,
    /// `mcrr p7, #1, Rt, Rt2, c0`.
    B2And,
    /// `mcrr p7, #2, Rt, Rt2, c0`.
    B2Or,
    /// `mcrr p7, #3, Rt, Rt2, c8`.
    BXorValid,
    /// `mcrr p7, #4, Rt, Rt2, c0`.
    BXorTrue,
    /// `mcrr p7, #5, Rt, Rt2, c8`.
    BXorFalse,
    /// `mcrr p7, #6, Rt, Rt2, c8`.
    IValid,
    /// `mcrr p7, #7, Rt, Rt2, c0`.
    IEqual,
    /// `mrc p7, #2, Rt, c0, c0, #0`.
    RandomByte,
    /// `mcr p7, #4, Rt, CRn, CRm, #0`.
    CountSet { tag: u8 },
    /// `mcr p7, #5, Rt, CRn, CRm, #1`.
    CountCheck { tag: u8 },
    /// `cdp p7, #0, c0, c0, c0, #1`.
    Panic,
}

/// Parity rule as observed in the §3.6.3.7 listing: `popcount(opc1) +
/// parity bit` is odd (see the module docs for the prose discrepancy).
/// Parity bit = opc2[0] for MCR/MRC/CDP, CRm[3] for MCRR.
///
/// Documentation only: acceptance is decided by the exact listing match in
/// `RcpOp::decode` (every listed encoding has good parity, so a parity
/// failure is always also "not listed"); `decode` only `debug_assert!`s it.
pub fn parity_ok(request: &CoprocRequest) -> bool {
    let (opc1, parity) = match *request {
        CoprocRequest::Mcr { opc1, opc2, .. }
        | CoprocRequest::Mrc { opc1, opc2, .. }
        | CoprocRequest::Cdp { opc1, opc2, .. } => (opc1, opc2 & 1),
        CoprocRequest::Mcrr { opc1, crm, .. } => (opc1, crm >> 3 & 1),
        CoprocRequest::Mrrc { .. } => return false,
    };
    (opc1.count_ones() + parity as u32) % 2 == 1
}

impl RcpOp {
    /// Validate and decode a CP7 request. `None` = RCP fault
    /// (`InvalidInstruction`). The `two` (no-delay) bit never affects
    /// acceptance.
    pub fn decode(request: &CoprocRequest) -> Option<Self> {
        let tag = |crn: u8, crm: u8| (crn << 4) | crm;
        let op = match *request {
            CoprocRequest::Mcr {
                opc1,
                crn,
                crm,
                opc2,
                ..
            } => match (opc1, opc2, crn, crm) {
                (0, 1, crn, crm) => Self::CanaryCheck { tag: tag(crn, crm) },
                (1, 0, 0, 0) => Self::BValid,
                (2, 0, 0, 0) => Self::BTrue,
                (3, 1, 0, 0) => Self::BFalse,
                (4, 0, crn, crm) => Self::CountSet { tag: tag(crn, crm) },
                (5, 1, crn, crm) => Self::CountCheck { tag: tag(crn, crm) },
                _ => return None,
            },
            CoprocRequest::Mrc {
                opc1,
                crn,
                crm,
                opc2,
                ..
            } => match (opc1, opc2, crn, crm) {
                (0, 1, crn, crm) => Self::CanaryGet { tag: tag(crn, crm) },
                (1, 0, 0, 0) => Self::CanaryStatus,
                (2, 0, 0, 0) => Self::RandomByte,
                _ => return None,
            },
            CoprocRequest::Mcrr { opc1, crm, .. } => match (opc1, crm) {
                (0, 8) => Self::B2Valid,
                (1, 0) => Self::B2And,
                (2, 0) => Self::B2Or,
                (3, 8) => Self::BXorValid,
                (4, 0) => Self::BXorTrue,
                (5, 8) => Self::BXorFalse,
                (6, 8) => Self::IValid,
                (7, 0) => Self::IEqual,
                (8, 0) => Self::Salt { core: 0 },
                (8, 1) => Self::Salt { core: 1 },
                _ => return None,
            },
            CoprocRequest::Cdp {
                opc1: 0,
                crd: 0,
                crn: 0,
                crm: 0,
                opc2: 1,
                ..
            } => Self::Panic,
            CoprocRequest::Cdp { .. } | CoprocRequest::Mrrc { .. } => return None,
        };
        debug_assert!(parity_ok(request), "listed RCP op with bad parity");
        Some(op)
    }

    /// Whether this op runs with the executing core's salt invalid.
    fn allowed_without_salt(self) -> bool {
        matches!(self, Self::CanaryStatus | Self::Salt { .. })
    }
}

fn is_bool(v: u32) -> bool {
    v == RCP_TRUE || v == RCP_FALSE
}

/// Assert `v == want` for a boolean: poison → `BoolInvalid`, the other
/// valid value → `BoolNotTrue` / `BoolNotFalse`.
fn assert_bool(v: u32, want_true: bool) -> Result<(), RcpFaultKind> {
    match (is_bool(v), v == RCP_TRUE, want_true) {
        (false, _, _) => Err(RcpFaultKind::BoolInvalid),
        (true, true, true) | (true, false, false) => Ok(()),
        (true, false, true) => Err(RcpFaultKind::BoolNotTrue),
        (true, true, false) => Err(RcpFaultKind::BoolNotFalse),
    }
}

fn check(cond: bool, kind: RcpFaultKind) -> Result<(), RcpFaultKind> {
    if cond { Ok(()) } else { Err(kind) }
}

/// Execute a CP7 request on core `port.core_id` (CPACR already passed).
/// Not for the dual quiet loop, whose port does not track the running core.
/// On `Err` no RCP state has changed.
pub fn execute(
    port: &mut RcpPort<'_>,
    request: &CoprocRequest,
) -> Result<CoprocResponse, RcpFaultKind> {
    execute_on(port, port.core_id, None, request)
}

/// Execute in Non-secure state (datasheet §3.6.3.2): no instruction changes
/// the RCP or raises an RCP fault, reads give zero, and nothing is delayed.
/// `None` is a coprocessor error, for which the core raises UNDEFINSTR.
///
/// The datasheet does not say what `rcp_panic` does here. It gets the error,
/// so that the code after it does not run.
pub fn execute_non_secure(request: &CoprocRequest) -> Option<CoprocResponse> {
    match RcpOp::decode(request)? {
        RcpOp::Panic => None,
        RcpOp::CanaryStatus | RcpOp::CanaryGet { .. } | RcpOp::RandomByte => {
            Some(CoprocResponse::Word(0))
        }
        _ => Some(CoprocResponse::Done),
    }
}

/// Execute using the core selected by the bus context.
pub fn execute_on(
    port: &mut RcpPort<'_>,
    core_id: usize,
    now: Option<u64>,
    request: &CoprocRequest,
) -> Result<CoprocResponse, RcpFaultKind> {
    if port.rcp.fault.is_some() {
        return Err(RcpFaultKind::PortStalled);
    }
    let op = RcpOp::decode(request).ok_or(RcpFaultKind::InvalidInstruction)?;
    let me = port.rcp.cores[core_id];
    if !me.salt_valid && !op.allowed_without_salt() {
        return Err(RcpFaultKind::SaltUninitialized);
    }

    let (lo, hi, value) = match *request {
        CoprocRequest::Mcrr { lo, hi, .. } => (lo, hi, 0),
        CoprocRequest::Mcr { value, .. } => (0, 0, value),
        _ => (0, 0, 0),
    };

    if let Some(now) = now {
        let until = &mut port.rcp.until[core_id];
        let delay = if me.salt_valid && op != RcpOp::RandomByte && !request_is_two(request) {
            prng_output(me.prng) & 127
        } else {
            0
        };
        if *until > now || ((*until == 0 || *until < now) && delay != 0) {
            return Err(RcpFaultKind::Wait(delay));
        }
        *until = 0;
    }
    let response = match op {
        RcpOp::Salt { core } => {
            check(core_id == 0, RcpFaultKind::SaltWriteFromCore1)?;
            let target = &mut port.rcp.cores[core];
            check(!target.salt_valid, RcpFaultKind::SaltAlreadyValid)?;
            let salt = (hi as u64) << 32 | lo as u64;
            target.salt = salt;
            target.salt_valid = true;
            target.prng = (salt >> 40) as u32 & 0x00ff_ffff;
            CoprocResponse::Done
        }
        RcpOp::CanaryStatus => {
            CoprocResponse::Word(if me.salt_valid { RCP_TRUE } else { RCP_FALSE })
        }
        RcpOp::CanaryGet { tag } => CoprocResponse::Word(canary(me.salt, tag)),
        RcpOp::CanaryCheck { tag } => {
            check(value == canary(me.salt, tag), RcpFaultKind::CanaryMismatch)?;
            CoprocResponse::Done
        }
        RcpOp::BValid => {
            check(is_bool(value), RcpFaultKind::BoolInvalid)?;
            CoprocResponse::Done
        }
        RcpOp::BTrue => {
            assert_bool(value, true)?;
            CoprocResponse::Done
        }
        RcpOp::BFalse => {
            assert_bool(value, false)?;
            CoprocResponse::Done
        }
        RcpOp::B2Valid => {
            check(is_bool(lo) && is_bool(hi), RcpFaultKind::BoolInvalid)?;
            CoprocResponse::Done
        }
        RcpOp::B2And => {
            check(is_bool(lo) && is_bool(hi), RcpFaultKind::BoolInvalid)?;
            check(lo == RCP_TRUE && hi == RCP_TRUE, RcpFaultKind::BoolNotTrue)?;
            CoprocResponse::Done
        }
        RcpOp::B2Or => {
            check(is_bool(lo) && is_bool(hi), RcpFaultKind::BoolInvalid)?;
            check(lo == RCP_TRUE || hi == RCP_TRUE, RcpFaultKind::BoolNotTrue)?;
            CoprocResponse::Done
        }
        RcpOp::BXorValid => {
            check(is_bool(lo ^ hi), RcpFaultKind::BoolInvalid)?;
            CoprocResponse::Done
        }
        RcpOp::BXorTrue => {
            assert_bool(lo ^ hi, true)?;
            CoprocResponse::Done
        }
        RcpOp::BXorFalse => {
            assert_bool(lo ^ hi, false)?;
            CoprocResponse::Done
        }
        RcpOp::IValid => {
            check(lo ^ hi == RCP_INTXOR, RcpFaultKind::IntegerInvalid)?;
            CoprocResponse::Done
        }
        RcpOp::IEqual => {
            check(lo == hi, RcpFaultKind::IntegerMismatch)?;
            CoprocResponse::Done
        }
        RcpOp::RandomByte => {
            let state = if PRNG_OUTPUT_BEFORE_STEP {
                me.prng
            } else {
                prng_step(me.prng)
            };
            CoprocResponse::Word(prng_output(state) as u32)
        }
        RcpOp::CountSet { tag } => {
            port.rcp.cores[core_id].count = tag;
            CoprocResponse::Done
        }
        RcpOp::CountCheck { tag } => {
            check(tag == me.count, RcpFaultKind::CountMismatch)?;
            port.rcp.cores[core_id].count = me.count.wrapping_add(1);
            CoprocResponse::Done
        }
        RcpOp::Panic => return Err(RcpFaultKind::Panic),
    };

    // PRNG: one step per generated random number — every completed
    // delayed instruction and every `rcp_random_byte` (never delayed) —
    // but only if the executing core's salt was valid at issue.
    if me.salt_valid && (op == RcpOp::RandomByte || !request_is_two(request)) {
        let prng = &mut port.rcp.cores[core_id].prng;
        *prng = prng_step(*prng);
    }
    Ok(response)
}

fn request_is_two(request: &CoprocRequest) -> bool {
    match *request {
        CoprocRequest::Mcr { two, .. }
        | CoprocRequest::Mrc { two, .. }
        | CoprocRequest::Mcrr { two, .. }
        | CoprocRequest::Mrrc { two, .. }
        | CoprocRequest::Cdp { two, .. } => two,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SALTS: [u64; 6] = [
        0,
        u64::MAX,
        0x0123_4567_89ab_cdef,
        0xfedc_ba98_7654_3210,
        0xa5a5_5a5a_c3c3_3c3c,
        0x8000_0000_0000_0001,
    ];

    fn mcr(two: bool, opc1: u8, crn: u8, crm: u8, opc2: u8, value: u32) -> CoprocRequest {
        CoprocRequest::Mcr {
            two,
            opc1,
            crn,
            crm,
            opc2,
            value,
        }
    }
    fn mrc(two: bool, opc1: u8, crn: u8, crm: u8, opc2: u8) -> CoprocRequest {
        CoprocRequest::Mrc {
            two,
            opc1,
            crn,
            crm,
            opc2,
        }
    }
    fn mcrr(two: bool, opc1: u8, crm: u8, lo: u32, hi: u32) -> CoprocRequest {
        CoprocRequest::Mcrr {
            two,
            opc1,
            crm,
            lo,
            hi,
        }
    }

    fn salted(salt: u64) -> Rcp {
        let mut rcp = Rcp::default();
        rcp.cores.fill(RcpCoreState {
            salt,
            salt_valid: true,
            count: 0,
            prng: (salt >> 40) as u32,
        });
        rcp
    }

    fn run(
        rcp: &mut Rcp,
        core_id: usize,
        req: CoprocRequest,
    ) -> Result<CoprocResponse, RcpFaultKind> {
        execute(&mut RcpPort { rcp, core_id }, &req)
    }

    /// Run and require that a fault leaves the RCP state untouched.
    fn run_checked(
        rcp: &mut Rcp,
        core_id: usize,
        req: CoprocRequest,
    ) -> Result<CoprocResponse, RcpFaultKind> {
        let before = *rcp;
        let r = run(rcp, core_id, req);
        if r.is_err() {
            assert_eq!(*rcp, before, "fault must not change RCP state ({req:?})");
        }
        r
    }

    // ----- canary ----------------------------------------------------

    /// Straight transcription of the §3.6.3.5 prose, byte by byte.
    fn canary_prose(salt: u64, tag: u8) -> u32 {
        let sb = |n: u32| (salt >> (8 * n)) as u8;
        let b1 = sb(0) ^ (sb(3) & tag);
        let b2 = sb(1) ^ (sb(4) & !tag);
        let b3 = sb(2) ^ tag;
        u32::from_be_bytes([b3, b2, b1, 0])
    }

    #[test]
    fn latched_fault_stalls_every_instruction_on_both_cores() {
        let mut rcp = salted(0x1234_5678_9ABC_DEF0);
        let status = mrc(false, 1, 0, 0, 0);
        assert!(run(&mut rcp, 0, status).is_ok());
        rcp.fault = Some(RcpFaultKind::CanaryMismatch);
        for core in 0..2 {
            assert_eq!(
                run_checked(&mut rcp, core, status),
                Err(RcpFaultKind::PortStalled),
                "core {core}"
            );
        }
    }

    #[test]
    fn canary_matches_prose_for_all_tags() {
        for salt in SALTS {
            for tag in 0..=255u8 {
                assert_eq!(
                    canary(salt, tag),
                    canary_prose(salt, tag),
                    "salt {salt:#x} tag {tag:#x}"
                );
            }
        }
    }

    #[test]
    fn canary_distinct_tags_give_distinct_values_and_low_byte_zero() {
        for salt in SALTS {
            let mut seen = std::collections::HashSet::new();
            for tag in 0..=255u8 {
                let c = canary(salt, tag);
                assert_eq!(c & 0xff, 0);
                assert!(seen.insert(c), "duplicate canary for tag {tag:#x}");
            }
        }
    }

    #[test]
    fn canary_get_and_check_round_trip_and_mismatch_faults() {
        for salt in SALTS {
            let mut rcp = salted(salt);
            for tag in [0x00u8, 0x5a, 0xff] {
                let (crn, crm) = (tag >> 4, tag & 0xf);
                let got = run(&mut rcp, 0, mrc(true, 0, crn, crm, 1)).unwrap();
                assert_eq!(got, CoprocResponse::Word(canary(salt, tag)));
                assert_eq!(
                    run(&mut rcp, 0, mcr(true, 0, crn, crm, 1, canary(salt, tag))),
                    Ok(CoprocResponse::Done)
                );
                for bit in 0..32 {
                    assert_eq!(
                        run_checked(
                            &mut rcp,
                            0,
                            mcr(false, 0, crn, crm, 1, canary(salt, tag) ^ (1 << bit))
                        ),
                        Err(RcpFaultKind::CanaryMismatch)
                    );
                }
                // Canary of a different tag is rejected.
                let other = tag ^ 1;
                assert_eq!(
                    run_checked(&mut rcp, 0, mcr(true, 0, crn, crm, 1, canary(salt, other))),
                    Err(RcpFaultKind::CanaryMismatch)
                );
            }
        }
    }

    // ----- booleans / integers ---------------------------------------

    #[test]
    fn boolean_constants_match_sdk() {
        assert_eq!(RCP_TRUE, 0xa500a500);
        assert_eq!(RCP_FALSE, 0x00c300c3);
        assert_eq!(RCP_INTXOR, 0x96009600);
    }

    #[test]
    fn single_bool_ops_and_every_single_bit_flip() {
        let mut rcp = salted(1);
        let ok = Ok(CoprocResponse::Done);
        // (opc1, opc2) for bvalid / btrue / bfalse.
        let bvalid = |v| mcr(false, 1, 0, 0, 0, v);
        let btrue = |v| mcr(false, 2, 0, 0, 0, v);
        let bfalse = |v| mcr(true, 3, 0, 0, 1, v);
        assert_eq!(run(&mut rcp, 0, bvalid(RCP_TRUE)), ok);
        assert_eq!(run(&mut rcp, 0, bvalid(RCP_FALSE)), ok);
        assert_eq!(run(&mut rcp, 0, btrue(RCP_TRUE)), ok);
        assert_eq!(
            run_checked(&mut rcp, 0, btrue(RCP_FALSE)),
            Err(RcpFaultKind::BoolNotTrue)
        );
        assert_eq!(run(&mut rcp, 0, bfalse(RCP_FALSE)), ok);
        assert_eq!(
            run_checked(&mut rcp, 0, bfalse(RCP_TRUE)),
            Err(RcpFaultKind::BoolNotFalse)
        );
        for bit in 0..32 {
            for base in [RCP_TRUE, RCP_FALSE] {
                let v = base ^ (1 << bit);
                for req in [bvalid(v), btrue(v), bfalse(v)] {
                    assert_eq!(
                        run_checked(&mut rcp, 0, req),
                        Err(RcpFaultKind::BoolInvalid),
                        "{req:?}"
                    );
                }
            }
            let v = RCP_INTXOR ^ (1 << bit);
            assert_eq!(
                run_checked(&mut rcp, 0, mcrr(false, 6, 8, v, 0)),
                Err(RcpFaultKind::IntegerInvalid)
            );
        }
    }

    #[test]
    fn pair_bool_truth_tables() {
        const P: u32 = 0x1234_5678; // poison
        let vals = [RCP_TRUE, RCP_FALSE, P];
        let mut rcp = salted(7);
        for lo in vals {
            for hi in vals {
                let both_valid = lo != P && hi != P;
                let t = |v| v == RCP_TRUE;
                let expect = |ok: bool, kind| {
                    if ok {
                        Ok(CoprocResponse::Done)
                    } else {
                        Err(kind)
                    }
                };
                // b2valid
                assert_eq!(
                    run_checked(&mut rcp, 0, mcrr(false, 0, 8, lo, hi)),
                    expect(both_valid, RcpFaultKind::BoolInvalid)
                );
                // b2and
                let want = if !both_valid {
                    Err(RcpFaultKind::BoolInvalid)
                } else if t(lo) && t(hi) {
                    Ok(CoprocResponse::Done)
                } else {
                    Err(RcpFaultKind::BoolNotTrue)
                };
                assert_eq!(run_checked(&mut rcp, 0, mcrr(false, 1, 0, lo, hi)), want);
                // b2or: both valid AND at least one true
                let want = if !both_valid {
                    Err(RcpFaultKind::BoolInvalid)
                } else if t(lo) || t(hi) {
                    Ok(CoprocResponse::Done)
                } else {
                    Err(RcpFaultKind::BoolNotTrue)
                };
                assert_eq!(run_checked(&mut rcp, 0, mcrr(true, 2, 0, lo, hi)), want);
            }
        }
        // XOR forms: value = lo ^ hi, mask arbitrary.
        for mask in [0u32, 0xffff_ffff, 0x1357_9bdf] {
            for v in vals {
                let (lo, hi) = (v ^ mask, mask);
                let valid = v != P;
                let expect = |ok: bool, kind| {
                    if ok {
                        Ok(CoprocResponse::Done)
                    } else {
                        Err(kind)
                    }
                };
                assert_eq!(
                    run_checked(&mut rcp, 0, mcrr(false, 3, 8, lo, hi)),
                    expect(valid, RcpFaultKind::BoolInvalid)
                );
                let want_true = match v {
                    RCP_TRUE => Ok(CoprocResponse::Done),
                    RCP_FALSE => Err(RcpFaultKind::BoolNotTrue),
                    _ => Err(RcpFaultKind::BoolInvalid),
                };
                assert_eq!(
                    run_checked(&mut rcp, 0, mcrr(false, 4, 0, lo, hi)),
                    want_true
                );
                let want_false = match v {
                    RCP_FALSE => Ok(CoprocResponse::Done),
                    RCP_TRUE => Err(RcpFaultKind::BoolNotFalse),
                    _ => Err(RcpFaultKind::BoolInvalid),
                };
                assert_eq!(
                    run_checked(&mut rcp, 0, mcrr(false, 5, 8, lo, hi)),
                    want_false
                );
            }
        }
    }

    #[test]
    fn integer_ops() {
        let mut rcp = salted(3);
        for x in [0u32, 1, 0xdead_beef, u32::MAX] {
            assert_eq!(
                run(&mut rcp, 0, mcrr(false, 6, 8, x, x ^ RCP_INTXOR)),
                Ok(CoprocResponse::Done)
            );
            assert_eq!(
                run_checked(&mut rcp, 0, mcrr(false, 6, 8, x, x)),
                Err(RcpFaultKind::IntegerInvalid)
            );
            assert_eq!(
                run(&mut rcp, 0, mcrr(true, 7, 0, x, x)),
                Ok(CoprocResponse::Done)
            );
            assert_eq!(
                run_checked(&mut rcp, 0, mcrr(true, 7, 0, x, x ^ 0x100)),
                Err(RcpFaultKind::IntegerMismatch)
            );
        }
    }

    // ----- sequence counter -----------------------------------------

    fn count_set(tag: u8) -> CoprocRequest {
        mcr(false, 4, tag >> 4, tag & 0xf, 0, 0)
    }
    fn count_check(tag: u8) -> CoprocRequest {
        mcr(true, 5, tag >> 4, tag & 0xf, 1, 0)
    }

    #[test]
    fn counter_set_check_increment_and_wrap() {
        let mut rcp = salted(9);
        run(&mut rcp, 0, count_set(0xfd)).unwrap();
        for tag in [0xfd, 0xfe, 0xff, 0x00, 0x01] {
            assert_eq!(run(&mut rcp, 0, count_check(tag)), Ok(CoprocResponse::Done));
        }
        assert_eq!(rcp.cores[0].count, 0x02);
        // Mismatch faults and does not increment.
        assert_eq!(
            run_checked(&mut rcp, 0, count_check(0x05)),
            Err(RcpFaultKind::CountMismatch)
        );
        assert_eq!(rcp.cores[0].count, 0x02);
        run(&mut rcp, 0, count_check(0x02)).unwrap();
    }

    #[test]
    fn counter_is_per_core() {
        let mut rcp = salted(9);
        run(&mut rcp, 0, count_set(0x10)).unwrap();
        run(&mut rcp, 1, count_set(0x80)).unwrap();
        run(&mut rcp, 0, count_check(0x10)).unwrap();
        run(&mut rcp, 1, count_check(0x80)).unwrap();
        assert_eq!((rcp.cores[0].count, rcp.cores[1].count), (0x11, 0x81));
        assert_eq!(
            run_checked(&mut rcp, 1, count_check(0x11)),
            Err(RcpFaultKind::CountMismatch)
        );
    }

    // ----- salt -------------------------------------------------------

    fn salt_write(core: u8, lo: u32, hi: u32) -> CoprocRequest {
        mcrr(false, 8, core, lo, hi)
    }

    #[test]
    fn core0_writes_both_salts_once() {
        let mut rcp = Rcp::default();
        run(&mut rcp, 0, salt_write(0, 0x1111_2222, 0x3344_5566)).unwrap();
        run(&mut rcp, 0, salt_write(1, 0xaaaa_bbbb, 0xccdd_eeff)).unwrap();
        assert_eq!(rcp.cores[0].salt, 0x3344_5566_1111_2222);
        assert_eq!(rcp.cores[1].salt, 0xccdd_eeff_aaaa_bbbb);
        assert!(rcp.cores[0].salt_valid && rcp.cores[1].salt_valid);
        // PRNG seeded from salt[63:40] (core 1: seeded, then untouched
        // since core 1 executed nothing).
        assert_eq!(rcp.cores[1].prng, 0xccddee);
        for core in [0, 1] {
            assert_eq!(
                run_checked(&mut rcp, 0, salt_write(core, 0, 0)),
                Err(RcpFaultKind::SaltAlreadyValid)
            );
        }
    }

    #[test]
    fn salt_write_from_core1_faults() {
        for target in [0, 1] {
            let mut rcp = Rcp::default();
            assert_eq!(
                run_checked(&mut rcp, 1, salt_write(target, 1, 2)),
                Err(RcpFaultKind::SaltWriteFromCore1)
            );
        }
    }

    #[test]
    fn uninitialised_salt_allows_only_status_and_salt_writes() {
        let status = mrc(false, 1, 0, 0, 0);
        for core in [0usize, 1] {
            let mut rcp = Rcp::default();
            assert_eq!(
                run(&mut rcp, core, status),
                Ok(CoprocResponse::Word(RCP_FALSE))
            );
            for req in listed_requests() {
                let op = RcpOp::decode(&req).unwrap();
                if matches!(op, RcpOp::CanaryStatus | RcpOp::Salt { .. }) {
                    continue;
                }
                assert_eq!(
                    run_checked(&mut rcp, core, req),
                    Err(RcpFaultKind::SaltUninitialized),
                    "{op:?}"
                );
            }
        }
        // Salt valid on core 0 only: core 1 still uninitialised.
        let mut rcp = Rcp::default();
        run(&mut rcp, 0, salt_write(0, 1, 2)).unwrap();
        assert_eq!(run(&mut rcp, 0, status), Ok(CoprocResponse::Word(RCP_TRUE)));
        assert_eq!(
            run(&mut rcp, 1, status),
            Ok(CoprocResponse::Word(RCP_FALSE))
        );
        assert_eq!(
            run_checked(&mut rcp, 1, mrc(false, 2, 0, 0, 0)),
            Err(RcpFaultKind::SaltUninitialized)
        );
    }

    #[test]
    fn panic_always_faults() {
        let mut rcp = salted(5);
        for two in [false, true] {
            let req = CoprocRequest::Cdp {
                two,
                opc1: 0,
                crd: 0,
                crn: 0,
                crm: 0,
                opc2: 1,
            };
            assert_eq!(run_checked(&mut rcp, 0, req), Err(RcpFaultKind::Panic));
        }
    }

    /// With the salt invalid, `rcp_panic` reports `SaltUninitialized`: the
    /// salt gate (§3.6.3.1: everything but status/salt faults) runs before
    /// the op. Both are RCP faults that halt; only the reported kind differs.
    #[test]
    fn panic_with_salt_invalid_reports_salt_uninitialized() {
        let mut rcp = Rcp::default();
        let req = CoprocRequest::Cdp {
            two: false,
            opc1: 0,
            crd: 0,
            crn: 0,
            crm: 0,
            opc2: 1,
        };
        assert_eq!(
            run_checked(&mut rcp, 0, req),
            Err(RcpFaultKind::SaltUninitialized)
        );
    }

    // ----- validation -------------------------------------------------

    /// Independent transcription of the §3.6.3.7 listing (opc1, opc2 or CRm,
    /// tag allowed) per instruction kind.
    fn listed(req: &CoprocRequest) -> bool {
        match *req {
            CoprocRequest::Mcr {
                opc1,
                crn,
                crm,
                opc2,
                ..
            } => {
                let untagged = crn == 0 && crm == 0;
                matches!(
                    (opc1, opc2, untagged),
                    (0, 1, _) | (1, 0, true) | (2, 0, true) | (3, 1, true) | (4, 0, _) | (5, 1, _)
                )
            }
            CoprocRequest::Mrc {
                opc1,
                crn,
                crm,
                opc2,
                ..
            } => {
                let untagged = crn == 0 && crm == 0;
                matches!(
                    (opc1, opc2, untagged),
                    (0, 1, _) | (1, 0, true) | (2, 0, true)
                )
            }
            CoprocRequest::Mcrr { opc1, crm, .. } => {
                let parity_crm = [8, 0, 0, 8, 0, 8, 8, 0];
                (opc1 < 8 && crm == parity_crm[opc1 as usize]) || (opc1 == 8 && crm <= 1)
            }
            CoprocRequest::Cdp {
                opc1,
                crd,
                crn,
                crm,
                opc2,
                ..
            } => (opc1, crd, crn, crm, opc2) == (0, 0, 0, 0, 1),
            CoprocRequest::Mrrc { .. } => false,
        }
    }

    /// Every listed instruction (untagged forms; tags 0x00 / 0xa5 / 0xff),
    /// both delay variants.
    fn listed_requests() -> Vec<CoprocRequest> {
        let mut v = Vec::new();
        for two in [false, true] {
            for tag in [0x00u8, 0xa5, 0xff] {
                let (crn, crm) = (tag >> 4, tag & 0xf);
                v.push(mcr(two, 0, crn, crm, 1, 0));
                v.push(mcr(two, 4, crn, crm, 0, 0));
                v.push(mcr(two, 5, crn, crm, 1, 0));
                v.push(mrc(two, 0, crn, crm, 1));
            }
            v.push(mcr(two, 1, 0, 0, 0, RCP_TRUE));
            v.push(mcr(two, 2, 0, 0, 0, RCP_TRUE));
            v.push(mcr(two, 3, 0, 0, 1, RCP_FALSE));
            v.push(mrc(two, 1, 0, 0, 0));
            v.push(mrc(two, 2, 0, 0, 0));
            for (opc1, crm) in [
                (0, 8),
                (1, 0),
                (2, 0),
                (3, 8),
                (4, 0),
                (5, 8),
                (6, 8),
                (7, 0),
                (8, 0),
                (8, 1),
            ] {
                v.push(mcrr(two, opc1, crm, RCP_TRUE, RCP_TRUE));
            }
            v.push(CoprocRequest::Cdp {
                two,
                opc1: 0,
                crd: 0,
                crn: 0,
                crm: 0,
                opc2: 1,
            });
        }
        v
    }

    #[test]
    fn listed_encodings_all_have_odd_parity() {
        for req in listed_requests() {
            assert!(parity_ok(&req), "{req:?}");
        }
    }

    #[test]
    fn exhaustive_mcr_mrc_validation() {
        for two in [false, true] {
            for opc1 in 0..8u8 {
                for opc2 in 0..8u8 {
                    for crn in 0..16u8 {
                        for crm in 0..16u8 {
                            for req in [
                                mcr(two, opc1, crn, crm, opc2, 0),
                                mrc(two, opc1, crn, crm, opc2),
                            ] {
                                let ok = RcpOp::decode(&req).is_some();
                                assert_eq!(ok, listed(&req), "{req:?}");
                                if ok {
                                    assert!(parity_ok(&req));
                                    // Datasheet structural rules.
                                    let max = if matches!(req, CoprocRequest::Mcr { .. }) {
                                        6
                                    } else {
                                        2
                                    };
                                    assert!(opc1 <= max);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn exhaustive_mcrr_mrrc_validation() {
        for two in [false, true] {
            for opc1 in 0..16u8 {
                for crm in 0..16u8 {
                    let req = mcrr(two, opc1, crm, 0, 0);
                    let ok = RcpOp::decode(&req).is_some();
                    assert_eq!(ok, listed(&req), "{req:?}");
                    if ok {
                        assert!(parity_ok(&req) && opc1 <= 8);
                        assert!(crm & 7 == 0 || (opc1 == 8 && crm & 7 == 1));
                    }
                    let mrrc = CoprocRequest::Mrrc { two, opc1, crm };
                    assert_eq!(RcpOp::decode(&mrrc), None);
                }
            }
        }
    }

    #[test]
    fn exhaustive_cdp_validation() {
        for two in [false, true] {
            for opc1 in 0..16u8 {
                for opc2 in 0..8u8 {
                    for crd in 0..16u8 {
                        for crn in 0..16u8 {
                            for crm in 0..16u8 {
                                let req = CoprocRequest::Cdp {
                                    two,
                                    opc1,
                                    crd,
                                    crn,
                                    crm,
                                    opc2,
                                };
                                assert_eq!(RcpOp::decode(&req).is_some(), listed(&req));
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn invalid_encoding_faults_before_salt_check() {
        // Uninitialised salt + invalid encoding → InvalidInstruction.
        let mut rcp = Rcp::default();
        assert_eq!(
            run_checked(&mut rcp, 0, mcr(false, 6, 0, 0, 1, 0)),
            Err(RcpFaultKind::InvalidInstruction)
        );
        // bvalid with the parity bit flipped.
        let mut rcp = salted(1);
        assert_eq!(
            run_checked(&mut rcp, 0, mcr(false, 1, 0, 0, 1, RCP_TRUE)),
            Err(RcpFaultKind::InvalidInstruction)
        );
        // bvalid with a stray tag.
        assert_eq!(
            run_checked(&mut rcp, 0, mcr(false, 1, 0, 1, 0, RCP_TRUE)),
            Err(RcpFaultKind::InvalidInstruction)
        );
    }

    // ----- PRNG -------------------------------------------------------

    #[test]
    fn lfsr_all_zero_shifts_in_one() {
        for &(_, width, taps) in &LFSRS {
            assert_eq!(lfsr_step(0, width, taps), 1);
        }
        assert_eq!(prng_step(0), 1 << 20 | 1 << 15 | 1 << 8 | 1);
    }

    #[test]
    fn lfsr_hand_vectors() {
        // 4-bit, taps 0xc: 0b1000 → feedback bit3=1 → 0b0001.
        assert_eq!(lfsr_step(0b1000, 4, 0xc), 0b0001);
        // 0b1100 → parity(0b1100)=0 → 0b1000.
        assert_eq!(lfsr_step(0b1100, 4, 0xc), 0b1000);
        // 8-bit, taps 0xb4: 0x80 → (0x80&0xb4)=0x80 → fb 1 → 0x01.
        assert_eq!(lfsr_step(0x80, 8, 0xb4), 0x01);
        // 0xb4 → popcount 4 → fb 0 → 0x68.
        assert_eq!(lfsr_step(0xb4, 8, 0xb4), 0x68);
    }

    #[test]
    fn each_lfsr_is_maximal_length() {
        for &(_, width, taps) in &LFSRS {
            let period = (1u32 << width) - 1;
            let mut s = 1;
            let mut seen = std::collections::HashSet::new();
            for _ in 0..period {
                assert!(seen.insert(s));
                s = lfsr_step(s, width, taps);
            }
            assert_eq!(s, 1, "width {width} taps {taps:#x}");
            assert!(!seen.contains(&0));
        }
    }

    #[test]
    fn prng_step_keeps_sub_lfsrs_independent() {
        // Stepping the packed state equals stepping each field alone.
        for state in [0u32, 0xffffff, 0x123456, 0x800080, 0x0f0f0f] {
            let next = prng_step(state);
            for &(lsb, width, taps) in &LFSRS {
                let mask = (1 << width) - 1;
                assert_eq!(
                    next >> lsb & mask,
                    lfsr_step(state >> lsb & mask, width, taps)
                );
            }
            assert_eq!(next >> 24, 0);
        }
    }

    #[test]
    fn prng_output_hand_vectors() {
        assert_eq!(prng_output(0), 0x00);
        // Six XOR taps all 1 → 0, majority 1 → every bit 1.
        assert_eq!(prng_output(0x00ff_ffff), 0xff);
        // Only bit 9: output bit 1 has XOR tap 9; majorities see one vote.
        assert_eq!(prng_output(1 << 9), 0x02);
        // Only bit 14: XOR taps of bits 6, 3, 0.
        assert_eq!(prng_output(1 << 14), 0x49);
        // Bits 9 + 12: bit 7 majority (9,12,21) = 1; bit 1 XOR 9; bit 2 XOR 12
        // (majority 7,22,9 has one vote); bit 3 XOR 12.
        assert_eq!(prng_output(1 << 9 | 1 << 12), 0x8e);
    }

    /// §3.6.3.6 LFSR list, transcribed again: (lsb, width, taps).
    #[test]
    fn lfsr_table_matches_datasheet() {
        assert_eq!(
            LFSRS,
            [(20, 4, 0xc), (15, 5, 0x14), (8, 7, 0x60), (0, 8, 0xb4)]
        );
    }

    /// Golden `prng_step` vectors. Produced by a Python script that
    /// transcribes the §3.6.3.6 prose independently of this module
    /// (0x123456 → 0x24e9ac also re-derived by hand: fields 0x1/0x04/0x34/
    /// 0x56 → 0x2/0x09/0x69/0xac).
    #[test]
    fn prng_step_golden_vectors() {
        for (state, next) in [
            (0x12_3456, 0x24_e9ac),
            (0xab_cdef, 0x57_1bdf),
            (0x80_0080, 0x10_8101),
            (0xff_ffff, 0xef_7efe),
            (0x0f_0f0f, 0x1e_1e1f),
        ] {
            assert_eq!(prng_step(state), next, "state {state:#08x}");
        }
    }

    /// Golden `prng_output` bytes from the same independent script.
    #[test]
    fn prng_output_golden_vectors() {
        for (state, out) in [
            (0x12_3456, 0xcd),
            (0xab_cdef, 0x94),
            (0x80_0080, 0xb0),
            (0xff_ffff, 0xff),
            (0x0f_0f0f, 0x95),
        ] {
            assert_eq!(prng_output(state), out, "state {state:#08x}");
        }
    }

    /// Second transcription of the §3.6.3.6 output table in a different
    /// shape (XOR taps as a bitmask, majority taps as a list), indexed by
    /// output bit 0..=7.
    fn prng_output_reference(state: u32) -> u8 {
        const fn m(bits: [u32; 6]) -> u32 {
            (1 << bits[0])
                | (1 << bits[1])
                | (1 << bits[2])
                | (1 << bits[3])
                | (1 << bits[4])
                | (1 << bits[5])
        }
        const XOR_MASK: [u32; 8] = [
            m([11, 3, 4, 19, 10, 14]),  // bit 0
            m([4, 16, 11, 18, 9, 6]),   // bit 1
            m([15, 13, 20, 21, 8, 12]), // bit 2
            m([23, 12, 7, 16, 14, 5]),  // bit 3
            m([4, 19, 17, 0, 18, 7]),   // bit 4
            m([7, 5, 2, 18, 11, 1]),    // bit 5
            m([14, 21, 19, 6, 16, 13]), // bit 6
            m([7, 17, 6, 16, 13, 8]),   // bit 7
        ];
        const MAJ: [[u32; 3]; 8] = [
            [1, 2, 9],    // bit 0
            [14, 21, 16], // bit 1
            [7, 22, 9],   // bit 2
            [17, 3, 15],  // bit 3
            [18, 11, 3],  // bit 4
            [18, 14, 7],  // bit 5
            [4, 14, 6],   // bit 6
            [9, 12, 21],  // bit 7
        ];
        let mut out = 0u8;
        for b in 0..8 {
            let x = (state & XOR_MASK[b]).count_ones() & 1;
            let votes: u32 = MAJ[b].iter().map(|&n| state >> n & 1).sum();
            let maj = u32::from(votes >= 2);
            out |= ((x ^ maj) as u8) << b;
        }
        out
    }

    #[test]
    fn prng_output_matches_second_transcription() {
        // Every single-bit and two-bit state pins each XOR tap and every
        // majority pair; a strided sweep covers mixed states.
        for i in 0..24 {
            assert_eq!(prng_output(1 << i), prng_output_reference(1 << i));
            for j in 0..i {
                let s = 1 << i | 1 << j;
                assert_eq!(prng_output(s), prng_output_reference(s), "{s:#x}");
            }
        }
        for s in (0..1u32 << 24).step_by(4099) {
            assert_eq!(prng_output(s), prng_output_reference(s), "{s:#x}");
        }
    }

    /// Golden `rcp_random_byte` sequence for salt 0x0123456789abcdef
    /// (seed 0x012345), from the independent script. The "before" sequence
    /// is the "after" sequence shifted by one, so this also pins
    /// `PRNG_OUTPUT_BEFORE_STEP`.
    #[test]
    fn random_byte_golden_sequence() {
        let mut rcp = salted(0x0123_4567_89ab_cdef);
        let got: Vec<u32> = (0..16)
            .map(|_| match run(&mut rcp, 0, mrc(true, 2, 0, 0, 0)).unwrap() {
                CoprocResponse::Word(w) => w,
                other => panic!("{other:?}"),
            })
            .collect();
        let want: [u32; 16] = if PRNG_OUTPUT_BEFORE_STEP {
            [
                0x7b, 0xfe, 0x44, 0x0b, 0xda, 0xe2, 0xe3, 0x34, 0x69, 0xa6, 0x59, 0xd2, 0x9d, 0x6c,
                0x16, 0xe3,
            ]
        } else {
            [
                0xfe, 0x44, 0x0b, 0xda, 0xe2, 0xe3, 0x34, 0x69, 0xa6, 0x59, 0xd2, 0x9d, 0x6c, 0x16,
                0xe3, 0x3f,
            ]
        };
        assert_eq!(got, want);
    }

    #[test]
    fn random_byte_returns_output_then_steps() {
        let salt = 0xabcd_ef00_0000_0000u64;
        let mut rcp = salted(salt);
        let mut state = (salt >> 40) as u32;
        for two in [false, true, false, true] {
            let got = run(&mut rcp, 0, mrc(two, 2, 0, 0, 0)).unwrap();
            let sampled = if PRNG_OUTPUT_BEFORE_STEP {
                state
            } else {
                prng_step(state)
            };
            assert_eq!(got, CoprocResponse::Word(prng_output(sampled) as u32));
            state = prng_step(state);
            assert_eq!(rcp.cores[0].prng, state, "exactly one step per random_byte");
        }
        // Determinism: same salt → same sequence.
        let seq = |salt| {
            let mut r = salted(salt);
            (0..16)
                .map(|_| run(&mut r, 0, mrc(true, 2, 0, 0, 0)).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(seq(salt), seq(salt));
        assert_ne!(seq(salt), seq(salt ^ 1 << 40));
    }

    #[test]
    fn prng_steps_once_per_completed_delayed_instruction() {
        let salt = 0x5555_aaaa_0000_0001u64;
        for req in listed_requests() {
            let op = RcpOp::decode(&req).unwrap();
            if matches!(op, RcpOp::Salt { .. } | RcpOp::Panic) {
                continue;
            }
            let mut rcp = salted(salt);
            // Make the assertion pass for this op.
            let req = match (req, op) {
                (
                    CoprocRequest::Mcr {
                        two,
                        crn,
                        crm,
                        opc2,
                        opc1,
                        ..
                    },
                    RcpOp::CanaryCheck { tag },
                ) => mcr(two, opc1, crn, crm, opc2, canary(salt, tag)),
                (_, RcpOp::CountCheck { tag }) => {
                    rcp.cores[0].count = tag;
                    req
                }
                (CoprocRequest::Mcrr { two, opc1, crm, .. }, RcpOp::BXorFalse) => {
                    mcrr(two, opc1, crm, RCP_FALSE, 0)
                }
                (
                    CoprocRequest::Mcrr { two, opc1, crm, .. },
                    RcpOp::BXorTrue | RcpOp::BXorValid,
                ) => mcrr(two, opc1, crm, RCP_TRUE, 0),
                (CoprocRequest::Mcrr { two, opc1, crm, .. }, RcpOp::IValid) => {
                    mcrr(two, opc1, crm, RCP_INTXOR, 0)
                }
                _ => req,
            };
            let before = rcp.cores[0].prng;
            run(&mut rcp, 0, req).unwrap_or_else(|e| panic!("{op:?}: {e:?}"));
            let steps = if op == RcpOp::RandomByte || !request_is_two(&req) {
                1
            } else {
                0
            };
            let expect = (0..steps).fold(before, |s, _| prng_step(s));
            assert_eq!(rcp.cores[0].prng, expect, "{req:?}");
            // Other core untouched.
            assert_eq!(rcp.cores[1].prng, (salt >> 40) as u32);
        }
    }

    #[test]
    fn prng_step_rules_for_salt_writes_and_faults() {
        // Delayed salt write validating core 0: seeds, no step.
        let mut rcp = Rcp::default();
        run(&mut rcp, 0, salt_write(0, 0, 0x1234_5600)).unwrap();
        assert_eq!(rcp.cores[0].prng, 0x123456);
        // Delayed core-1 salt write on core 0 (core 0 valid): steps core 0.
        run(&mut rcp, 0, salt_write(1, 0, 0xabcd_ef00)).unwrap();
        assert_eq!(rcp.cores[0].prng, prng_step(0x123456));
        assert_eq!(rcp.cores[1].prng, 0xabcdef);
        // Status with salt invalid: no step (state stays 0).
        let mut rcp = Rcp::default();
        run(&mut rcp, 0, mrc(false, 1, 0, 0, 0)).unwrap();
        assert_eq!(rcp.cores[0].prng, 0);
        // Faulting delayed instruction: no step (checked by run_checked).
        let mut rcp = salted(0xffff_ff00_0000_0000);
        assert!(run_checked(&mut rcp, 0, mcr(false, 2, 0, 0, 0, RCP_FALSE)).is_err());
    }

    // ----- assembler encoding table ----------------------------------

    /// (hw1, hw2, expected op, no-delay) — every encoding produced by
    /// `arm-none-eabi-as -mcpu=cortex-m33 -mthumb` from the mnemonic in the
    /// comment (pico-sdk `hardware/rcp.h` templates), except the one line
    /// marked hand-derived (gas rejects `mrc2 ..., APSR_nzcv`).
    const ASM_TABLE: &[(u16, u16, RcpOp, bool)] = &[
        (0xEC41, 0x0780, RcpOp::Salt { core: 0 }, false), // mcrr p7, #8, r0, r1, c0
        (0xFC41, 0x0780, RcpOp::Salt { core: 0 }, true),  // mcrr2 p7, #8, r0, r1, c0
        (0xEC41, 0x0781, RcpOp::Salt { core: 1 }, false), // mcrr p7, #8, r0, r1, c1
        (0xFC41, 0x0781, RcpOp::Salt { core: 1 }, true),  // mcrr2 p7, #8, r0, r1, c1
        (0xEC40, 0x0780, RcpOp::Salt { core: 0 }, false), // mcrr p7, #8, r0, r0, c0 (crt0)
        (0xEC40, 0x0781, RcpOp::Salt { core: 1 }, false), // mcrr p7, #8, r0, r0, c1 (crt0)
        (0xEE30, 0x2710, RcpOp::CanaryStatus, false),     // mrc p7, #1, r2, c0, c0, #0
        (0xFE30, 0x2710, RcpOp::CanaryStatus, true),      // mrc2 p7, #1, r2, c0, c0, #0
        (0xEE30, 0xF710, RcpOp::CanaryStatus, false),     // mrc p7, #1, APSR_nzcv, c0, c0, #0
        (0xFE30, 0xF710, RcpOp::CanaryStatus, true),      // (hand-derived: above + bit 12)
        (0xEE10, 0x2730, RcpOp::CanaryGet { tag: 0x00 }, false), // mrc p7, #0, r2, c0, c0, #1
        (0xFE10, 0x2730, RcpOp::CanaryGet { tag: 0x00 }, true), // mrc2 p7, #0, r2, c0, c0, #1
        (0xEE1F, 0x273F, RcpOp::CanaryGet { tag: 0xff }, false), // mrc p7, #0, r2, c15, c15, #1
        (0xFE1F, 0x273F, RcpOp::CanaryGet { tag: 0xff }, true), // mrc2 p7, #0, r2, c15, c15, #1
        (0xEE00, 0x2730, RcpOp::CanaryCheck { tag: 0x00 }, false), // mcr p7, #0, r2, c0, c0, #1
        (0xFE00, 0x2730, RcpOp::CanaryCheck { tag: 0x00 }, true), // mcr2 p7, #0, r2, c0, c0, #1
        (0xEE0F, 0x273F, RcpOp::CanaryCheck { tag: 0xff }, false), // mcr p7, #0, r2, c15, c15, #1
        (0xFE0F, 0x273F, RcpOp::CanaryCheck { tag: 0xff }, true), // mcr2 p7, #0, r2, c15, c15, #1
        (0xEE20, 0x2710, RcpOp::BValid, false),           // mcr p7, #1, r2, c0, c0, #0
        (0xFE20, 0x2710, RcpOp::BValid, true),            // mcr2 p7, #1, r2, c0, c0, #0
        (0xEE40, 0x2710, RcpOp::BTrue, false),            // mcr p7, #2, r2, c0, c0, #0
        (0xFE40, 0x2710, RcpOp::BTrue, true),             // mcr2 p7, #2, r2, c0, c0, #0
        (0xEE60, 0x2730, RcpOp::BFalse, false),           // mcr p7, #3, r2, c0, c0, #1
        (0xFE60, 0x2730, RcpOp::BFalse, true),            // mcr2 p7, #3, r2, c0, c0, #1
        (0xEC43, 0x2708, RcpOp::B2Valid, false),          // mcrr p7, #0, r2, r3, c8
        (0xFC43, 0x2708, RcpOp::B2Valid, true),           // mcrr2 p7, #0, r2, r3, c8
        (0xEC43, 0x2710, RcpOp::B2And, false),            // mcrr p7, #1, r2, r3, c0
        (0xFC43, 0x2710, RcpOp::B2And, true),             // mcrr2 p7, #1, r2, r3, c0
        (0xEC43, 0x2720, RcpOp::B2Or, false),             // mcrr p7, #2, r2, r3, c0
        (0xFC43, 0x2720, RcpOp::B2Or, true),              // mcrr2 p7, #2, r2, r3, c0
        (0xEC43, 0x2738, RcpOp::BXorValid, false),        // mcrr p7, #3, r2, r3, c8
        (0xFC43, 0x2738, RcpOp::BXorValid, true),         // mcrr2 p7, #3, r2, r3, c8
        (0xEC43, 0x2740, RcpOp::BXorTrue, false),         // mcrr p7, #4, r2, r3, c0
        (0xFC43, 0x2740, RcpOp::BXorTrue, true),          // mcrr2 p7, #4, r2, r3, c0
        (0xEC43, 0x2758, RcpOp::BXorFalse, false),        // mcrr p7, #5, r2, r3, c8
        (0xFC43, 0x2758, RcpOp::BXorFalse, true),         // mcrr2 p7, #5, r2, r3, c8
        (0xEC43, 0x2768, RcpOp::IValid, false),           // mcrr p7, #6, r2, r3, c8
        (0xFC43, 0x2768, RcpOp::IValid, true),            // mcrr2 p7, #6, r2, r3, c8
        (0xEC43, 0x2770, RcpOp::IEqual, false),           // mcrr p7, #7, r2, r3, c0
        (0xFC43, 0x2770, RcpOp::IEqual, true),            // mcrr2 p7, #7, r2, r3, c0
        (0xEE50, 0x2710, RcpOp::RandomByte, false),       // mrc p7, #2, r2, c0, c0, #0
        (0xFE50, 0x2710, RcpOp::RandomByte, true),        // mrc2 p7, #2, r2, c0, c0, #0
        (0xEE80, 0x0710, RcpOp::CountSet { tag: 0x00 }, false), // mcr p7, #4, r0, c0, c0, #0
        (0xFE80, 0x0710, RcpOp::CountSet { tag: 0x00 }, true), // mcr2 p7, #4, r0, c0, c0, #0
        (0xEE8F, 0x071F, RcpOp::CountSet { tag: 0xff }, false), // mcr p7, #4, r0, c15, c15, #0
        (0xFE8F, 0x071F, RcpOp::CountSet { tag: 0xff }, true), // mcr2 p7, #4, r0, c15, c15, #0
        (0xEEA0, 0x0730, RcpOp::CountCheck { tag: 0x00 }, false), // mcr p7, #5, r0, c0, c0, #1
        (0xFEA0, 0x0730, RcpOp::CountCheck { tag: 0x00 }, true), // mcr2 p7, #5, r0, c0, c0, #1
        (0xEEAF, 0x073F, RcpOp::CountCheck { tag: 0xff }, false), // mcr p7, #5, r0, c15, c15, #1
        (0xFEAF, 0x073F, RcpOp::CountCheck { tag: 0xff }, true), // mcr2 p7, #5, r0, c15, c15, #1
        (0xEE00, 0x0720, RcpOp::Panic, false),            // cdp p7, #0, c0, c0, c0, #1
        (0xFE00, 0x0720, RcpOp::Panic, true),             // cdp2 p7, #0, c0, c0, c0, #1
    ];

    #[test]
    fn assembler_encodings_decode_to_the_listed_ops() {
        let state = crate::cpu::CpuState::default();
        for &(hw1, hw2, op, two) in ASM_TABLE {
            let insn = crate::cpu::decode::decode(hw1, Some(hw2)).unwrap();
            let (cp, req) = crate::cpu::coproc::build_request(&state, &insn);
            assert_eq!(cp, 7, "{hw1:04X} {hw2:04X}");
            assert_eq!(RcpOp::decode(&req), Some(op), "{hw1:04X} {hw2:04X}");
            assert_eq!(request_is_two(&req), two, "{hw1:04X} {hw2:04X}");
        }
        // mrrc p7, #0, r2, r3, c0 — never an RCP instruction.
        let insn = crate::cpu::decode::decode(0xEC53, Some(0x2700)).unwrap();
        let (_, req) = crate::cpu::coproc::build_request(&state, &insn);
        assert_eq!(RcpOp::decode(&req), None);
    }
}
