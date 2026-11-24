//! Coprocessor access control and dispatch for the Cortex-M33 external
//! coprocessor interface (Phase R-4 coproc Step 0).
//!
//! RP2350 attaches three coprocessors to each Cortex-M33 (RP2350 datasheet
//! §3.6): CP0 = GPIO coprocessor (GPIOC), CP4 / CP5 = double-precision
//! coprocessor (DCP, Secure / Non-secure instance), CP7 = redundancy
//! coprocessor (RCP). CP10 / CP11 are the FPU and are handled by the VFP
//! decode/execute path, never by this module.
//!
//! Execution of an `MCR`/`MRC`/`MCRR`/`MRRC`/`CDP` (and `2` forms) is:
//!
//! 1. **CPACR check** ([`cp_enabled`]): the `CPn` field decides access —
//!    `0b00` deny, `0b01` privileged only (Handler mode or
//!    `CONTROL.nPRIV == 0`), `0b11` full, `0b10` reserved (treated as deny).
//!    A denied access surfaces [`CpuError::NoCoprocessor`], which the
//!    system layer delivers as a NOCP UsageFault (`crate::sysexc`, same as
//!    the VFP gate); the instruction does not retire.
//! 2. **Dispatch** ([`dispatch`]) by coprocessor number to a handler that
//!    receives a [`CoprocRequest`] (register values already read) and
//!    returns a [`CoprocResponse`]. Handlers get `&mut CpuState` (for
//!    purely per-core coprocessor state such as the DCP registers), the
//!    bus (for coprocessors that are a fast path onto an MMIO block, e.g.
//!    GPIOC → SIO) and the [`CoprocPorts`] side-band context (for
//!    system-owned coprocessor state shared between cores, e.g. the RCP,
//!    whose core 0 port writes both salts), so each kind plugs in as one
//!    more `match` arm.
//! 3. **Writeback** of MRC/MRRC results, including the `MRC APSR_nzcv`
//!    form (`Rt == 15` transfers bits [31:28] into APSR.NZCV; a stubbed
//!    coprocessor has no value to transfer and leaves APSR unchanged).
//!
//! Implemented coprocessors: CP0 = GPIOC ([`super::gpioc`], Step 1), which
//! maps onto the SIO GPIO registers through the bus, CP7 = RCP
//! ([`super::rcp`], Step 2), whose system-owned state reaches the handler
//! through the [`CoprocPorts`] side-band context, and CP4 / CP5 = DCP
//! ([`super::dcp`], Step 3), whose per-core instances live in
//! `CpuState::dcp`. A coprocessor that rejects an encoding
//! ([`CoprocFault::Undefined`]) surfaces [`CpuError::UndefinedInstruction`]
//! carrying the first halfword, delivered as an UNDEFINSTR UsageFault by
//! the system layer. An RCP fault ([`CoprocFault::Rcp`]) surfaces
//! [`CpuError::RcpFault`] (NMI on both cores under `FaultPolicy::Deliver`,
//! see `cpu::rcp`; halt otherwise). A listed instruction the
//! emulator does not model yet ([`CoprocFault::Unimplemented`], e.g. DCP
//! ddiv) surfaces [`CpuError::Unimplemented`] (halt). CP7 when no RCP is
//! attached (bare CPU harness) is still served by the silent stub (writes
//! ignored, reads return 0 into general registers, `MRC APSR_nzcv` leaves
//! APSR unchanged), i.e. the pre-Step-0 behaviour, behind the CPACR gate.
//!
//! Out of scope (KNOWN LIMITATIONS): Secure/Non-secure CPACR banking and
//! NSACR (the emulator runs everything as Secure), NOCP / UNDEFINSTR
//! UsageFault delivery.

use essiun_core::bus::{BusAccessor, BusError};

use super::dcp;
use super::decode::DecodedInsn;
use super::execute::CpuError;
use super::gpioc;
use super::rcp::{self, RcpFaultKind, RcpPort};
use super::state::{CpuState, ExecMode};

/// CPACR MMIO address (SCB, ARMv8-M). Read through the bus so the executor
/// stays decoupled from the SCS object — the SystemBus routes this offset to
/// `Scs`. A bus that does not map the SCS (e.g. a bare `MockBus`) returns an
/// error, which is treated as "every coprocessor disabled".
pub const CPACR_ADDR: u32 = 0xE000_ED88;

/// CONTROL.nPRIV (bit 0): Thread mode is unprivileged.
pub const CONTROL_NPRIV: u8 = 0x01;

/// Current CPACR value, or 0 (all access denied) when the bus has no SCS.
pub fn read_cpacr<Ctx, B: BusAccessor<Ctx>>(bus: &mut B, ctx: &Ctx) -> u32 {
    bus.read_sysreg32(ctx, CPACR_ADDR).unwrap_or(0)
}

/// ARMv8-M privilege: Handler mode is always privileged; Thread mode is
/// privileged unless `CONTROL.nPRIV` (bit 0) is set.
pub fn is_privileged(state: &CpuState) -> bool {
    state.mode == ExecMode::Handler || state.control & CONTROL_NPRIV == 0
}

/// Whether CPACR grants access to coprocessor `coproc` (0..=15) at the
/// given privilege level. `CPn` occupies CPACR bits `[2n+1:2n]` (so CP10 =
/// `[21:20]`, CP11 = `[23:22]`).
pub fn cp_enabled(cpacr: u32, coproc: u8, privileged: bool) -> bool {
    match (cpacr >> (2 * (coproc as u32 & 0xF))) & 0b11 {
        0b01 => privileged,
        0b11 => true,
        // 0b00 = access denied, 0b10 = reserved (UNPREDICTABLE; deny).
        _ => false,
    }
}

/// Operation presented to a coprocessor handler, with the core-register
/// operands already read. `two` distinguishes the `MCR2`/`MRC2`/... forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoprocRequest {
    /// MCR: `value` (Rt) → coprocessor.
    Mcr {
        two: bool,
        opc1: u8,
        crn: u8,
        crm: u8,
        opc2: u8,
        value: u32,
    },
    /// MRC: coprocessor → one word.
    Mrc {
        two: bool,
        opc1: u8,
        crn: u8,
        crm: u8,
        opc2: u8,
    },
    /// MCRR: `lo` (Rt) and `hi` (Rt2) → coprocessor, as one operation.
    Mcrr {
        two: bool,
        opc1: u8,
        crm: u8,
        lo: u32,
        hi: u32,
    },
    /// MRRC: coprocessor → two words (`lo` → Rt, `hi` → Rt2).
    Mrrc { two: bool, opc1: u8, crm: u8 },
    /// CDP: coprocessor-internal data processing.
    Cdp {
        two: bool,
        opc1: u8,
        crd: u8,
        crn: u8,
        crm: u8,
        opc2: u8,
    },
}

/// A coprocessor handler's reply. `Word` answers `Mrc`, `Pair` answers
/// `Mrrc`, `Done` answers the write / data-processing requests. `Stub`
/// answers any request to a coprocessor that is not modelled yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoprocResponse {
    Done,
    Word(u32),
    Pair {
        lo: u32,
        hi: u32,
    },
    /// Silent stub (pre-Step-0 `CoprocStub` contract): no transfer value
    /// exists. MRC/MRRC general-register destinations are written with 0,
    /// `MRC APSR_nzcv` leaves APSR unchanged, and writes / CDP do nothing.
    Stub,
}

/// Why a coprocessor handler did not complete a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CoprocFault {
    /// The coprocessor rejects this encoding (UNDEFINED → UNDEFINSTR).
    Undefined,
    /// A bus access made on the coprocessor's behalf failed.
    Bus(BusError),
    /// The redundancy coprocessor (CP7) raised an RCP fault.
    Rcp(RcpFaultKind),
    /// A listed coprocessor instruction the emulator does not model yet.
    Unimplemented,
}

/// Coprocessor side-band context: per-system coprocessor state that is not
/// reachable through the bus and not owned by the executing core's
/// `CpuState`. Today only the RCP (whose core 0 port writes both cores'
/// salts, see [`super::rcp`]). `Default` = nothing attached (bare CPU
/// harness).
#[derive(Default)]
pub struct CoprocPorts<'a> {
    pub rcp: Option<RcpPort<'a>>,
}

impl From<gpioc::GpiocFault> for CoprocFault {
    fn from(fault: gpioc::GpiocFault) -> Self {
        match fault {
            gpioc::GpiocFault::Undefined => Self::Undefined,
            gpioc::GpiocFault::Bus(e) => Self::Bus(e),
        }
    }
}

/// Route a CPACR-approved request to coprocessor `coproc`.
///
/// * CP0 — GPIOC, a fast path onto the SIO GPIO registers through `bus`
///   (joins the system GPIO resolve via `SioWriteEffect::GpioDirty`).
/// * CP7 — RCP ([`super::rcp`]) through `ports.rcp`. Without an attached
///   RCP (bare CPU harness, no `Rp2350System`) CP7 keeps the Step 0 silent
///   stub, since there is no RCP state to act on.
/// * CP4 / CP5 — DCP ([`super::dcp`]) on the executing core's
///   `state.dcp[0]` (CP4: the instance of the current security state, always
///   Secure here) / `state.dcp[1]` (CP5: the Non-secure instance).
/// * everything else — silent stub.
pub fn dispatch<Ctx, B: BusAccessor<Ctx>>(
    coproc: u8,
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut CoprocPorts<'_>,
    request: CoprocRequest,
) -> Result<CoprocResponse, CoprocFault> {
    match coproc {
        0 => Ok(gpioc::execute(bus, ctx, &request)?),
        4 | 5 => dcp::execute(&mut state.dcp[coproc as usize - 4], &request).map_err(|f| match f {
            dcp::DcpFault::Undefined => CoprocFault::Undefined,
            dcp::DcpFault::Unimplemented => CoprocFault::Unimplemented,
        }),
        7 => match ports.rcp.as_mut() {
            Some(port) => rcp::execute(port, &request).map_err(CoprocFault::Rcp),
            None => Ok(CoprocResponse::Stub),
        },
        _ => Ok(CoprocResponse::Stub),
    }
}

/// Core-register operand read for MCR/MCRR. `Rt == 15` is UNPREDICTABLE;
/// the architectural PC (instruction address + 4) is supplied, matching the
/// other "read PC as operand" paths.
fn operand(state: &CpuState, reg: u8) -> u32 {
    if reg == 15 {
        state.architectural_pc()
    } else {
        state.read_reg(reg)
    }
}

/// Execute one decoded `Mcr`/`Mrc`/`Mcrr`/`Mrrc`/`Cdp`. Returns `Ok(true)`
/// (fall through to the next instruction) on success.
pub fn execute<Ctx, B: BusAccessor<Ctx>>(
    state: &mut CpuState,
    bus: &mut B,
    ctx: &Ctx,
    ports: &mut CoprocPorts<'_>,
    insn: &DecodedInsn,
) -> Result<bool, CpuError> {
    let (coproc, request) = build_request(state, insn);

    // ExecuteCPCheck: CPACR gates the access before the coprocessor sees it.
    if !cp_enabled(read_cpacr(bus, ctx), coproc, is_privileged(state)) {
        return Err(CpuError::NoCoprocessor);
    }

    let response = match dispatch(coproc, state, bus, ctx, ports, request) {
        Ok(response) => response,
        Err(CoprocFault::Undefined) => {
            return Err(CpuError::UndefinedInstruction {
                halfword: first_halfword(insn),
            });
        }
        Err(CoprocFault::Bus(e)) => return Err(CpuError::BusError(e)),
        Err(CoprocFault::Rcp(kind)) => return Err(CpuError::RcpFault { kind }),
        Err(CoprocFault::Unimplemented) => return Err(CpuError::Unimplemented(*insn)),
    };
    write_back(state, insn, response);
    Ok(true)
}

/// Re-encode the first halfword of a decoded coprocessor instruction (for
/// [`CpuError::UndefinedInstruction`]; every field of hw1 is retained by
/// the lossless decode). Layouts as in `decode::decode_coproc_insn`.
fn first_halfword(insn: &DecodedInsn) -> u16 {
    let t = |two: bool| if two { 0x1000u16 } else { 0 };
    match *insn {
        DecodedInsn::Mcr { two, opc1, crn, .. } => {
            0xEE00 | t(two) | (opc1 as u16) << 5 | crn as u16
        }
        DecodedInsn::Mrc { two, opc1, crn, .. } => {
            0xEE10 | t(two) | (opc1 as u16) << 5 | crn as u16
        }
        DecodedInsn::Mcrr { two, rt2, .. } => 0xEC40 | t(two) | rt2 as u16,
        DecodedInsn::Mrrc { two, rt2, .. } => 0xEC50 | t(two) | rt2 as u16,
        DecodedInsn::Cdp { two, opc1, crn, .. } => {
            0xEE00 | t(two) | (opc1 as u16) << 4 | crn as u16
        }
        _ => unreachable!("coproc::first_halfword called with {insn:?}"),
    }
}

/// Split a decoded coprocessor instruction into its target coprocessor
/// number and the request (with MCR/MCRR source registers already read).
pub(crate) fn build_request(state: &CpuState, insn: &DecodedInsn) -> (u8, CoprocRequest) {
    match *insn {
        DecodedInsn::Mcr {
            two,
            coproc,
            opc1,
            crn,
            rt,
            opc2,
            crm,
        } => (
            coproc,
            CoprocRequest::Mcr {
                two,
                opc1,
                crn,
                crm,
                opc2,
                value: operand(state, rt),
            },
        ),
        DecodedInsn::Mrc {
            two,
            coproc,
            opc1,
            crn,
            opc2,
            crm,
            ..
        } => (
            coproc,
            CoprocRequest::Mrc {
                two,
                opc1,
                crn,
                crm,
                opc2,
            },
        ),
        DecodedInsn::Mcrr {
            two,
            coproc,
            opc1,
            rt,
            rt2,
            crm,
        } => (
            coproc,
            CoprocRequest::Mcrr {
                two,
                opc1,
                crm,
                lo: operand(state, rt),
                hi: operand(state, rt2),
            },
        ),
        DecodedInsn::Mrrc {
            two,
            coproc,
            opc1,
            crm,
            ..
        } => (coproc, CoprocRequest::Mrrc { two, opc1, crm }),
        DecodedInsn::Cdp {
            two,
            coproc,
            opc1,
            crd,
            crn,
            crm,
            opc2,
        } => (
            coproc,
            CoprocRequest::Cdp {
                two,
                opc1,
                crd,
                crn,
                crm,
                opc2,
            },
        ),
        _ => unreachable!("coproc::build_request called with {insn:?}"),
    }
}

/// Commit a coprocessor answer to the core registers.
fn write_back(state: &mut CpuState, insn: &DecodedInsn, response: CoprocResponse) {
    // A stubbed coprocessor reads as zero into general registers, but has
    // no value to move into APSR: `MRC APSR_nzcv` keeps the flags, as the
    // pre-Step-0 `CoprocStub` did (it never wrote APSR or PC).
    let response = match (insn, response) {
        (DecodedInsn::Mrc { rt: 15, .. }, CoprocResponse::Stub) => return,
        (DecodedInsn::Mrc { .. }, CoprocResponse::Stub) => CoprocResponse::Word(0),
        (DecodedInsn::Mrrc { .. }, CoprocResponse::Stub) => CoprocResponse::Pair { lo: 0, hi: 0 },
        (_, CoprocResponse::Stub) => CoprocResponse::Done,
        (_, response) => response,
    };
    match (insn, response) {
        (DecodedInsn::Mrc { rt: 15, .. }, CoprocResponse::Word(value)) => {
            // MRC APSR_nzcv: value[31:28] → N Z C V; Q/GE untouched.
            state.apsr.n = value & (1 << 31) != 0;
            state.apsr.z = value & (1 << 30) != 0;
            state.apsr.c = value & (1 << 29) != 0;
            state.apsr.v = value & (1 << 28) != 0;
        }
        (&DecodedInsn::Mrc { rt, .. }, CoprocResponse::Word(value)) => {
            state.write_reg(rt, value);
        }
        (&DecodedInsn::Mrrc { rt, rt2, .. }, CoprocResponse::Pair { lo, hi }) => {
            // Rt/Rt2 == 15 is UNPREDICTABLE: never let a coprocessor
            // transfer branch the CPU (the pre-Step-0 stub contract).
            if rt < 15 {
                state.write_reg(rt, lo);
            }
            if rt2 < 15 {
                state.write_reg(rt2, hi);
            }
        }
        (
            DecodedInsn::Mcr { .. } | DecodedInsn::Mcrr { .. } | DecodedInsn::Cdp { .. },
            CoprocResponse::Done,
        ) => {}
        (insn, response) => {
            unreachable!("coprocessor answered {insn:?} with {response:?}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::execute::execute_one;
    use crate::cpu::state::Registers;
    use essiun_core::bus::{BusError, MockBus};

    const BUS_BASE: u32 = 0x2000_0000;

    /// MockBus RAM plus a CPACR register at 0xE000_ED88, so the CPACR gate
    /// can be exercised without the full SystemBus.
    struct CpacrBus {
        ram: MockBus,
        cpacr: u32,
    }

    impl BusAccessor<()> for CpacrBus {
        fn read8(&mut self, ctx: &(), address: u32) -> Result<u8, BusError> {
            self.ram.read8(ctx, address)
        }
        fn read16(&mut self, ctx: &(), address: u32) -> Result<u16, BusError> {
            self.ram.read16(ctx, address)
        }
        fn read32(&mut self, ctx: &(), address: u32) -> Result<u32, BusError> {
            if address == CPACR_ADDR {
                return Ok(self.cpacr);
            }
            self.ram.read32(ctx, address)
        }
        fn write8(&mut self, ctx: &(), address: u32, value: u8) -> Result<(), BusError> {
            self.ram.write8(ctx, address, value)
        }
        fn write16(&mut self, ctx: &(), address: u32, value: u16) -> Result<(), BusError> {
            self.ram.write16(ctx, address, value)
        }
        fn write32(&mut self, ctx: &(), address: u32, value: u32) -> Result<(), BusError> {
            self.ram.write32(ctx, address, value)
        }
    }

    /// CPACR with full access (0b11) on every RP2350 coprocessor
    /// (CP0, CP4, CP5, CP7) and on the FPU (CP10/CP11).
    const CPACR_ALL_FULL: u32 = 0x00F0_CF03;

    fn setup(hw1: u16, hw2: u16, cpacr: u32) -> (CpuState, CpacrBus) {
        let state = CpuState {
            reg: Registers {
                pc: BUS_BASE,
                sp_main: 0x2004_0000,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut ram = MockBus::new(BUS_BASE, 0x100);
        ram.load(BUS_BASE, &hw1.to_le_bytes());
        ram.load(BUS_BASE + 2, &hw2.to_le_bytes());
        (state, CpacrBus { ram, cpacr })
    }

    // Encodings below come from `arm-none-eabi-as -mcpu=cortex-m33 -mthumb`.
    const MCR_P4_R3: (u16, u16) = (0xEE01, 0x3410); // mcr p4, #0, r3, c1, c0, #0
    const MRC_P4_R3: (u16, u16) = (0xEE10, 0x3410); // mrc p4, #0, r3, c0, c0, #0 (DCP RXVD)
    const MRC_P4_APSR: (u16, u16) = (0xEE11, 0xF410); // mrc p4, #0, APSR_nzcv, c1, c0, #0
    // CP7 without an attached RCP (bare `execute_one`) is the silent stub.
    const MCR_P7_R3: (u16, u16) = (0xEE01, 0x3710); // mcr p7, #0, r3, c1, c0, #0
    const MRC_P7_R3: (u16, u16) = (0xEE11, 0x3710); // mrc p7, #0, r3, c1, c0, #0
    const MRC_P7_APSR: (u16, u16) = (0xEE11, 0xF710); // mrc p7, #0, APSR_nzcv, c1, c0, #0
    const MRRC_P7_R2_R4: (u16, u16) = (0xEC54, 0x2715); // mrrc p7, #1, r2, r4, c5
    const MCRR_P7_R1_R2: (u16, u16) = (0xEC42, 0x1740); // mcrr p7, #4, r1, r2, c0
    const MRRC_P5_R2_R4: (u16, u16) = (0xEC54, 0x2515); // mrrc p5, #1, r2, r4, c5
    const MCRR_P0_R1_R2: (u16, u16) = (0xEC42, 0x1040); // mcrr p0, #4, r1, r2, c0
    const MCRR_P5_R1_R2: (u16, u16) = (0xEC42, 0x1540); // mcrr p5, #4, r1, r2, c0
    const CDP_P7: (u16, u16) = (0xEEFE, 0xF7ED); // cdp p7, #15, c15, c14, c13, #7
    const MRC_P0_R3: (u16, u16) = (0xEE10, 0x3018); // mrc p0, #0, r3, c0, c8
    const MRC_P1_R3: (u16, u16) = (0xEE10, 0x3110); // mrc p1, #0, r3, c0, c0
    const MRC2_P7_R6: (u16, u16) = (0xFE11, 0x6772); // mrc2 p7, #0, r6, c1, c2, #3
    const MRC_P7_R9: (u16, u16) = (0xEE53, 0x97D4); // mrc p7, #2, r9, c3, c4, #6

    // ----- CPACR field decoding ---------------------------------------

    #[test]
    fn cp_enabled_field_semantics() {
        for cp in 0u8..16 {
            let shift = 2 * cp as u32;
            for privileged in [false, true] {
                assert!(!cp_enabled(0b00 << shift, cp, privileged), "CP{cp} 0b00");
                assert_eq!(cp_enabled(0b01 << shift, cp, privileged), privileged);
                assert!(!cp_enabled(0b10 << shift, cp, privileged), "CP{cp} 0b10");
                assert!(cp_enabled(0b11 << shift, cp, privileged), "CP{cp} 0b11");
            }
        }
        // Fields are independent: enabling CP4 does not enable CP5.
        assert!(!cp_enabled(0b11 << 8, 5, true));
    }

    #[test]
    fn privilege_follows_mode_and_npriv() {
        let mut state = CpuState::default();
        assert!(is_privileged(&state), "reset Thread mode is privileged");
        state.control |= 0x01; // nPRIV
        assert!(!is_privileged(&state));
        state.mode = ExecMode::Handler;
        assert!(is_privileged(&state), "Handler mode ignores nPRIV");
    }

    // ----- CPACR gate on execution -------------------------------------

    #[test]
    fn disabled_coprocessor_raises_no_coprocessor() {
        for (hw1, hw2) in [
            MCR_P4_R3,
            MRC_P4_R3,
            MRRC_P5_R2_R4,
            MCRR_P5_R1_R2,
            MCRR_P0_R1_R2,
            CDP_P7,
            MRC2_P7_R6,
        ] {
            let (mut state, mut bus) = setup(hw1, hw2, 0);
            state.r[3] = 0x1234_5678;
            let err = execute_one(&mut state, &mut bus, &()).unwrap_err();
            assert_eq!(err, CpuError::NoCoprocessor, "{hw1:04X} {hw2:04X}");
            assert_eq!(state.pc, BUS_BASE, "faulting insn must not retire");
            assert_eq!(state.r[3], 0x1234_5678);
        }
    }

    #[test]
    fn bus_without_scs_denies_every_coprocessor() {
        // A bare MockBus has no CPACR → treated as 0 → denied.
        let mut ram = MockBus::new(BUS_BASE, 0x100);
        ram.load(BUS_BASE, &MRC_P0_R3.0.to_le_bytes());
        ram.load(BUS_BASE + 2, &MRC_P0_R3.1.to_le_bytes());
        let mut state = CpuState {
            reg: Registers {
                pc: BUS_BASE,
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(
            execute_one(&mut state, &mut ram, &()).unwrap_err(),
            CpuError::NoCoprocessor
        );
    }

    #[test]
    fn gate_uses_the_targeted_coprocessor_field() {
        // Only CP4 enabled: p4 runs, p0 / p5 / p7 fault.
        let cp4_only = 0b11 << 8;
        let (mut state, mut bus) = setup(MRC_P4_R3.0, MRC_P4_R3.1, cp4_only);
        execute_one(&mut state, &mut bus, &()).unwrap();
        for (hw1, hw2) in [MRC_P0_R3, MRRC_P5_R2_R4, MRC_P7_R9] {
            let (mut state, mut bus) = setup(hw1, hw2, cp4_only);
            assert_eq!(
                execute_one(&mut state, &mut bus, &()).unwrap_err(),
                CpuError::NoCoprocessor,
                "{hw1:04X} {hw2:04X}"
            );
        }
        // FPU enable alone (CP10/CP11) does not open the non-FP coprocessors.
        let (mut state, mut bus) = setup(MRC_P0_R3.0, MRC_P0_R3.1, 0x00F0_0000);
        assert_eq!(
            execute_one(&mut state, &mut bus, &()).unwrap_err(),
            CpuError::NoCoprocessor
        );
    }

    #[test]
    fn unassigned_coprocessor_is_denied_even_with_all_fields_set() {
        // CP1 has no coprocessor on RP2350; its CPACR field is RAZ in the
        // SCS model, so the architectural answer is NOCP. With a raw
        // all-ones CPACR (bus without the SCS mask) the gate itself would
        // open — the RAZ behaviour lives in `Scs` (see scs.rs tests).
        let (mut state, mut bus) = setup(MRC_P1_R3.0, MRC_P1_R3.1, CPACR_ALL_FULL);
        assert_eq!(
            execute_one(&mut state, &mut bus, &()).unwrap_err(),
            CpuError::NoCoprocessor
        );
    }

    #[test]
    fn privileged_only_field_checks_npriv() {
        let cp4_priv = 0b01 << 8;
        // Privileged Thread mode (nPRIV=0): allowed.
        let (mut state, mut bus) = setup(MRC_P4_R3.0, MRC_P4_R3.1, cp4_priv);
        state.r[3] = 0xFFFF_FFFF;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0);
        // Unprivileged Thread mode (nPRIV=1): NOCP.
        let (mut state, mut bus) = setup(MRC_P4_R3.0, MRC_P4_R3.1, cp4_priv);
        state.control |= 0x01;
        assert_eq!(
            execute_one(&mut state, &mut bus, &()).unwrap_err(),
            CpuError::NoCoprocessor
        );
        // Handler mode is privileged regardless of nPRIV.
        let (mut state, mut bus) = setup(MRC_P4_R3.0, MRC_P4_R3.1, cp4_priv);
        state.control |= 0x01;
        state.mode = ExecMode::Handler;
        execute_one(&mut state, &mut bus, &()).unwrap();
        // Full access (0b11) ignores privilege.
        let (mut state, mut bus) = setup(MRC_P4_R3.0, MRC_P4_R3.1, 0b11 << 8);
        state.control |= 0x01;
        execute_one(&mut state, &mut bus, &()).unwrap();
    }

    // ----- Stub contract behind an open gate (unchanged from R-2) ------
    // (CP4/CP5 are the DCP since Step 3; the stub is exercised on CP7,
    // which is the stub here only because `execute_one` attaches no RCP.)

    #[test]
    fn mcr_is_side_effect_only() {
        let (mut state, mut bus) = setup(MCR_P7_R3.0, MCR_P7_R3.1, CPACR_ALL_FULL);
        state.r[3] = 0xCAFE_BABE;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0xCAFE_BABE);
        assert_eq!(state.pc, BUS_BASE + 4);
    }

    #[test]
    fn mrc_stub_writes_zero() {
        let (mut state, mut bus) = setup(MRC_P7_R3.0, MRC_P7_R3.1, CPACR_ALL_FULL);
        state.r[3] = 0xDEAD_BEEF;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0);
        assert_eq!(state.pc, BUS_BASE + 4);
    }

    #[test]
    fn mrrc_stub_writes_zero_to_both() {
        let (mut state, mut bus) = setup(MRRC_P7_R2_R4.0, MRRC_P7_R2_R4.1, CPACR_ALL_FULL);
        state.r[2] = 0xAAAA_AAAA;
        state.r[4] = 0xBBBB_BBBB;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!((state.r[2], state.r[4]), (0, 0));
        assert_eq!(state.pc, BUS_BASE + 4);
    }

    #[test]
    fn mcrr_and_cdp_touch_no_core_register() {
        // (CP0 is GPIOC since Step 1 and needs SIO on the bus — see
        // cpu::gpioc tests; CP4/CP5 are the DCP since Step 3.)
        for (hw1, hw2) in [MCRR_P7_R1_R2, CDP_P7] {
            let (mut state, mut bus) = setup(hw1, hw2, CPACR_ALL_FULL);
            for r in 0..13 {
                state.r[r] = 0x1000 + r as u32;
            }
            let before = state.r;
            execute_one(&mut state, &mut bus, &()).unwrap();
            assert_eq!(state.r, before, "{hw1:04X} {hw2:04X}");
            assert_eq!(state.pc, BUS_BASE + 4);
        }
    }

    #[test]
    fn mrc_apsr_nzcv_on_stub_coprocessor_leaves_apsr_unchanged() {
        // `mrc p7, ..., APSR_nzcv, ...` on a stubbed coprocessor (CP7, no
        // RCP attached): the stub has no value to transfer, so NZCV keep
        // their previous values (the pre-Step-0 `CoprocStub` never touched
        // APSR) instead of being cleared by a fake zero read. Both flag
        // patterns guard against "cleared" and "set" regressions. PC is
        // not written. (Implemented coprocessors transfer value[31:28] —
        // see `gpioc::tests::mrc_apsr_nzcv_takes_the_top_nibble_of_gpio_in`.)
        for flags in [(true, true, true, true), (true, false, true, false)] {
            let (mut state, mut bus) = setup(MRC_P7_APSR.0, MRC_P7_APSR.1, CPACR_ALL_FULL);
            (state.apsr.n, state.apsr.z, state.apsr.c, state.apsr.v) = flags;
            state.apsr.q = true;
            state.apsr.ge = 0b1010;
            let regs = state.r;
            execute_one(&mut state, &mut bus, &()).unwrap();
            assert_eq!(state.pc, BUS_BASE + 4, "Rt=15 must not branch");
            assert_eq!(
                (state.apsr.n, state.apsr.z, state.apsr.c, state.apsr.v),
                flags
            );
            assert!(state.apsr.q);
            assert_eq!(state.apsr.ge, 0b1010);
            assert_eq!(state.r, regs, "no general register is written");
        }
    }

    #[test]
    fn mrc_apsr_nzcv_writeback_maps_each_bit() {
        // Exercise the writeback helper with a non-zero coprocessor answer
        // (no real coprocessor yet, so drive the match arm directly).
        let insn = DecodedInsn::Mrc {
            two: false,
            coproc: 4,
            opc1: 0,
            crn: 1,
            rt: 15,
            opc2: 0,
            crm: 0,
        };
        for nibble in 0u32..16 {
            let mut state = CpuState::default();
            state.apsr.q = true;
            write_back(
                &mut state,
                &insn,
                CoprocResponse::Word(nibble << 28 | 0x0FFF_FFFF),
            );
            assert_eq!(
                (state.apsr.n, state.apsr.z, state.apsr.c, state.apsr.v),
                (
                    nibble & 8 != 0,
                    nibble & 4 != 0,
                    nibble & 2 != 0,
                    nibble & 1 != 0
                ),
                "nibble {nibble:04b}"
            );
            assert!(state.apsr.q, "Q is not part of APSR_nzcv");
            assert_eq!(state.pc, 0);
        }
    }

    #[test]
    fn mrrc_writeback_never_targets_pc() {
        let insn = DecodedInsn::Mrrc {
            two: false,
            coproc: 5,
            opc1: 0,
            rt: 15,
            rt2: 15,
            crm: 0,
        };
        let mut state = CpuState {
            reg: Registers {
                pc: 0x1000,
                ..Default::default()
            },
            ..Default::default()
        };
        write_back(&mut state, &insn, CoprocResponse::Pair { lo: 1, hi: 2 });
        assert_eq!(state.pc, 0x1000);
    }

    #[test]
    fn mcr_mcrr_operands_reach_the_coprocessor() {
        // The request built for dispatch carries the register values.
        let mut state = CpuState::default();
        state.r[1] = 0x1111_1111;
        state.r[2] = 0x2222_2222;
        let (_, req) = build_request(
            &state,
            &DecodedInsn::Mcrr {
                two: false,
                coproc: 0,
                opc1: 4,
                rt: 1,
                rt2: 2,
                crm: 0,
            },
        );
        assert_eq!(
            req,
            CoprocRequest::Mcrr {
                two: false,
                opc1: 4,
                crm: 0,
                lo: 0x1111_1111,
                hi: 0x2222_2222,
            }
        );
        let (cp, req) = build_request(
            &state,
            &DecodedInsn::Mcr {
                two: true,
                coproc: 7,
                opc1: 1,
                crn: 2,
                rt: 2,
                opc2: 3,
                crm: 4,
            },
        );
        assert_eq!(cp, 7);
        assert_eq!(
            req,
            CoprocRequest::Mcr {
                two: true,
                opc1: 1,
                crn: 2,
                crm: 4,
                opc2: 3,
                value: 0x2222_2222,
            }
        );
    }

    #[test]
    fn first_halfword_reencodes_the_fetched_hw1() {
        // Assembler vectors (arm-none-eabi-as -mcpu=cortex-m33) covering
        // every form, both `2` variants and non-zero hw1 fields.
        for (hw1, hw2) in [
            MCR_P4_R3,
            MRC_P4_R3,
            MRC_P4_APSR,
            MRRC_P5_R2_R4,
            MCRR_P0_R1_R2,
            CDP_P7,
            MRC2_P7_R6,
            MRC_P7_R9,
            (0xFEEF, 0x93B2), // mcr2 p3, #7, r9, c15, c2, #5
            (0xFE74, 0x0C3E), // mrc2 p12, #3, r0, c4, c14, #1
            (0xFC4E, 0xC9F7), // mcrr2 p9, #15, r12, r14, c7
            (0xEC5B, 0x5D93), // mrrc p13, #9, r5, r11, c3
            (0xFEA2, 0x1683), // cdp2 p6, #10, c1, c2, c3, #4
        ] {
            let insn = crate::cpu::decode::decode(hw1, Some(hw2)).unwrap();
            assert_eq!(first_halfword(&insn), hw1, "{insn:?}");
        }
    }

    #[test]
    fn coproc_insn_skipped_by_it_block_does_not_check_cpacr() {
        // A coprocessor instruction whose IT condition fails is not
        // executed, so CPACR is never consulted (no NOCP).
        let (mut state, mut bus) = setup(MRC_P4_R3.0, MRC_P4_R3.1, 0);
        // ITSTATE for "IT EQ" with Z clear: firstcond=EQ(0000), mask=1000.
        state.it_state = 0x08;
        state.apsr.z = false;
        state.r[3] = 0x55;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0x55);
        assert_eq!(state.pc, BUS_BASE + 4);
    }

    // ----- CP4 / CP5 routing (Step 3, DCP) -----------------------------

    // arm-none-eabi-as -mcpu=cortex-m33 -mthumb.
    const WXUP_P4_R1_R2: (u16, u16) = (0xEC42, 0x1410); // mcrr p4, #1, r1, r2, c0
    const WXUP_P5_R1_R2: (u16, u16) = (0xEC42, 0x1510); // mcrr p5, #1, r1, r2, c0
    const REFD_P4_R3_R4: (u16, u16) = (0xEC54, 0x340A); // mrrc p4, #0, r3, r4, c10
    const REFD_P5_R3_R4: (u16, u16) = (0xEC54, 0x350A); // mrrc p5, #0, r3, r4, c10
    const RXVD_P5_APSR: (u16, u16) = (0xEE10, 0xF510); // mrc p5, #0, APSR_nzcv, c0, c0, #0
    // PCMP apsr_nzcv. binutils 2.47 rejects `mrc2 ..., apsr_nzcv`; the
    // encoding is identical to `mrc2 p4, #0, r15, c0, c0, #1`.
    const PCMP_P4_APSR: (u16, u16) = (0xFE10, 0xF430);
    const CDP2_P4: (u16, u16) = (0xFE00, 0x0401); // cdp2 p4, #0, c0, c0, c1, #0
    const RDDD_P4_R1_R2: (u16, u16) = (0xEC52, 0x1470); // mrrc p4, #7, r1, r2, c0

    fn step(state: &mut CpuState, bus: &mut CpacrBus, insn: (u16, u16)) -> Result<(), CpuError> {
        bus.ram.load(BUS_BASE, &insn.0.to_le_bytes());
        bus.ram.load(BUS_BASE + 2, &insn.1.to_le_bytes());
        state.pc = BUS_BASE;
        execute_one(state, bus, &())
    }

    #[test]
    fn cp4_and_cp5_reach_separate_dcp_instances() {
        let (mut state, mut bus) = setup(0, 0, CPACR_ALL_FULL);
        // -2.0 into CP4 X, +inf into CP5 X.
        state.r[1] = 0;
        state.r[2] = 0xC000_0000;
        step(&mut state, &mut bus, WXUP_P4_R1_R2).unwrap();
        state.r[2] = 0x7FF0_0000;
        step(&mut state, &mut bus, WXUP_P5_R1_R2).unwrap();
        assert_eq!(state.dcp[0].xf, crate::cpu::dcp::FLAG_SIGN);
        assert_eq!(state.dcp[0].xe, 0x400);
        assert_eq!(state.dcp[1].xf, crate::cpu::dcp::FLAG_INF);
        assert_eq!(state.dcp[1].xe, 0x7FF);
        step(&mut state, &mut bus, REFD_P4_R3_R4).unwrap();
        assert_eq!((state.r[3], state.r[4]), state.dcp[0].refd());
        assert_eq!(state.r[3] >> 28, 0b1000, "CP4 flags: negative");
        step(&mut state, &mut bus, REFD_P5_R3_R4).unwrap();
        assert_eq!(state.r[3] >> 28, 0b0010, "CP5 flags: infinity");
        // RXVD APSR_nzcv on CP5: C = inf; and it ends CP5's sequence only.
        step(&mut state, &mut bus, RXVD_P5_APSR).unwrap();
        let a = state.apsr;
        assert_eq!((a.n, a.z, a.c, a.v), (false, false, true, false));
        assert!(!state.dcp[1].engaged());
        assert!(state.dcp[0].engaged());
        // PCMP APSR_nzcv on CP4: N = engaged, and the peek keeps it set.
        step(&mut state, &mut bus, PCMP_P4_APSR).unwrap();
        assert!(state.apsr.n);
        assert!(state.dcp[0].engaged());
        assert_eq!(state.pc, BUS_BASE + 4, "Rt=15 must not branch");
    }

    #[test]
    fn dcp_rejects_unlisted_encodings_as_undefined() {
        for insn in [MCR_P4_R3, MRC_P4_APSR, CDP2_P4] {
            let (mut state, mut bus) = setup(insn.0, insn.1, CPACR_ALL_FULL);
            state.r[3] = 0x55;
            assert_eq!(
                execute_one(&mut state, &mut bus, &()).unwrap_err(),
                CpuError::UndefinedInstruction { halfword: insn.0 }
            );
            assert_eq!(state.pc, BUS_BASE);
            assert_eq!(state.r[3], 0x55);
            assert_eq!(state.dcp, [crate::cpu::dcp::DcpState::default(); 2]);
        }
    }

    #[test]
    fn out_of_scope_dcp_instruction_halts_as_unimplemented() {
        // RDDD (ddiv's terminal read) is listed but not modelled yet.
        let (mut state, mut bus) = setup(RDDD_P4_R1_R2.0, RDDD_P4_R1_R2.1, CPACR_ALL_FULL);
        state.r[1] = 0x11;
        let err = execute_one(&mut state, &mut bus, &()).unwrap_err();
        assert!(
            matches!(
                err,
                CpuError::Unimplemented(DecodedInsn::Mrrc {
                    coproc: 4,
                    opc1: 7,
                    ..
                })
            ),
            "{err:?}"
        );
        assert_eq!(state.pc, BUS_BASE);
        assert_eq!(state.r[1], 0x11);
    }

    #[test]
    fn cpacr_gate_precedes_the_dcp() {
        for insn in [WXUP_P4_R1_R2, MCR_P4_R3, RDDD_P4_R1_R2] {
            let (mut state, mut bus) = setup(insn.0, insn.1, CPACR_ALL_FULL & !(0b11 << 8));
            assert_eq!(
                execute_one(&mut state, &mut bus, &()).unwrap_err(),
                CpuError::NoCoprocessor
            );
            assert_eq!(state.dcp, [crate::cpu::dcp::DcpState::default(); 2]);
        }
        // CP5 has its own field.
        let (mut state, mut bus) = setup(WXUP_P5_R1_R2.0, WXUP_P5_R1_R2.1, 0b11 << 8);
        assert_eq!(
            execute_one(&mut state, &mut bus, &()).unwrap_err(),
            CpuError::NoCoprocessor
        );
    }

    // ----- CP7 routing (Step 2) ----------------------------------------

    use crate::cpu::execute::execute_one_with_coproc;
    use crate::cpu::rcp::{Rcp, RcpFaultKind, RcpPort};

    // mrc p7, #1, r3, c0, c0, #0 (rcp_canary_status) — arm-none-eabi-as.
    const MRC_P7_STATUS_R3: (u16, u16) = (0xEE30, 0x3710);

    fn run_with_rcp(
        state: &mut CpuState,
        bus: &mut CpacrBus,
        rcp: &mut Rcp,
        core_id: usize,
    ) -> Result<(), CpuError> {
        let mut ports = CoprocPorts {
            rcp: Some(RcpPort { rcp, core_id }),
        };
        execute_one_with_coproc(state, bus, &(), &mut ports)
    }

    #[test]
    fn cp7_without_attached_rcp_is_the_silent_stub() {
        let (mut state, mut bus) = setup(MRC_P7_STATUS_R3.0, MRC_P7_STATUS_R3.1, CPACR_ALL_FULL);
        state.r[3] = 0xDEAD_BEEF;
        execute_one(&mut state, &mut bus, &()).unwrap();
        assert_eq!(state.r[3], 0);
    }

    #[test]
    fn cp7_with_attached_rcp_reaches_the_rcp() {
        let (mut state, mut bus) = setup(MRC_P7_STATUS_R3.0, MRC_P7_STATUS_R3.1, CPACR_ALL_FULL);
        let mut rcp = Rcp::default();
        run_with_rcp(&mut state, &mut bus, &mut rcp, 0).unwrap();
        assert_eq!(state.r[3], crate::cpu::rcp::RCP_FALSE);
        assert_eq!(state.pc, BUS_BASE + 4);
    }

    #[test]
    fn rcp_fault_does_not_retire_or_write_back() {
        // mrc p7, #2, r9, c3, c4, #6: not a listed RCP encoding.
        let (mut state, mut bus) = setup(MRC_P7_R9.0, MRC_P7_R9.1, CPACR_ALL_FULL);
        state.r[9] = 0x1234_5678;
        let mut rcp = Rcp::default();
        assert_eq!(
            run_with_rcp(&mut state, &mut bus, &mut rcp, 0).unwrap_err(),
            CpuError::RcpFault {
                kind: RcpFaultKind::InvalidInstruction
            }
        );
        assert_eq!(state.pc, BUS_BASE);
        assert_eq!(state.r[9], 0x1234_5678);
    }

    #[test]
    fn cpacr_gate_precedes_the_rcp() {
        // CP7 denied -> NOCP even though the salt is invalid (which would
        // otherwise fault) and even for an invalid encoding.
        for (hw1, hw2) in [MRC_P7_STATUS_R3, MRC_P7_R9, CDP_P7] {
            let (mut state, mut bus) = setup(hw1, hw2, CPACR_ALL_FULL & !(0b11 << 14));
            let mut rcp = Rcp::default();
            assert_eq!(
                run_with_rcp(&mut state, &mut bus, &mut rcp, 0).unwrap_err(),
                CpuError::NoCoprocessor
            );
            assert_eq!(rcp, Rcp::default());
        }
    }
}
