//! System Control Space (SCS) for the RP2350 Cortex-M33.
//!
//! Hosts the small subset of SCB / SysTick / debug registers the MVP
//! cares about: ICSR (for VECTACTIVE / PENDSV / PENDST set-bits),
//! VTOR (vector table base), AIRCR (PRIGROUP / SYSRESETREQ scoreboard),
//! SCR, CCR, SHPR1-3 (system handler priorities), SHCSR, and CPACR (the
//! coprocessor / FPU access-control fields the executor enforces).
//!
//! The SCB implements the fault status registers CFSR / HFSR (W1C on the
//! architecturally defined bits), MMFAR / BFAR (plain R/W storage; nothing
//! latches them yet — BusFault/MemManage land in F2), and reworks SHCSR:
//! the enable and pended bits are software-writable storage, while the
//! `*ACT` bits are a read-only reflection of the per-core active-exception
//! stack, which now lives here (`active`) so ICSR.VECTACTIVE and
//! SHCSR.*ACT share one source of truth.
//!
//! The SCB latches the BusFault causes (PRECISERR + BFAR/BFARVALID,
//! IBUSERR, STKERR, UNSTKERR) and the UsageFault UNALIGNED / DIVBYZERO /
//! STKOF bits, and gives CCR its ARMv8-M shape: reset value 0x0000_0201
//! (bit 0 and STKALIGN are RES1), software-writable USERSETMPEND /
//! UNALIGN_TRP / DIV_0_TRP / BFHFNMIGN / STKOFHFNMIGN. The executor reads
//! CCR over the bus (like CPACR) when it needs UNALIGN_TRP / DIV_0_TRP /
//! STKOFHFNMIGN.
//!
//! The SCB implements ICSR.PENDNMISET / PENDNMICLR (NMI pending state,
//! read back in bit 31), the per-core SysTick timer
//! ([`crate::systick::SysTick`] at 0x010-0x01C; the CPU bus advances it to
//! the access tick), the RP2350 EPPB NMI_MASK0/1 registers (0xE008_0000,
//! core-local IRQ → NMI routing) and [`Scs::group_priority`] for
//! AIRCR.PRIGROUP (VECTKEY 0x05FA write protection, VECTKEYSTAT 0xFA05 and
//! ENDIANNESS = 0 on read were already modelled). The F3 follow-up adds the
//! ICSR status fields ([`icsr`]): RETTOBASE here, VECTPENDING / ISRPENDING
//! on the CPU bus read (they need the NVIC), ISRPREEMPT RAZ.
//!
//! The FP context registers FPCCR / FPCAR / FPDSCR (0xF34-0xF3C) give the
//! executor its ARMv8-M `ExecuteFPCheck` inputs: FPCCR.ASPEN decides
//! whether the first FP instruction of a new context sets CONTROL.FPCA,
//! and FPDSCR supplies that context's initial FPSCR. Only the Secure view
//! of a core running Secure is modelled. FPCCR.LSPEN
//! selects lazy FP context preservation: an exception entry that reserves
//! an extended frame records the deferred save here (FPCAR, LSPACT and the
//! USER / THREAD / *RDY / SPLIMVIOL capture bits, [`Scs::activate_lazy_fp`])
//! and the executor's `PreserveFPState` consumes it; see [`fpccr`].
//!
//! Anything else inside the 0xE000E000-0xE000EFFF window reads as 0 and
//! accepts writes silently — the upstream silent-stub policy used
//! is preserved for unimplemented registers.
//!
//! See DESIGN.md §6.1 / §10.9 for the MVP scope. RomFlash adds per-core
//! SAU storage and the Non-secure MPU setup needed by the ROM preamble.

mod banked;
pub(crate) use banked::*;

/// See [`Scs::may_be_pending`]. Not a part of the state of the core, so it is
/// neither saved nor shown.
#[derive(Clone, Copy)]
struct Unchecked(bool);

impl Default for Unchecked {
    fn default() -> Self {
        Self(true)
    }
}

impl std::fmt::Debug for Unchecked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("_")
    }
}

/// System Control Space register set (MVP).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Scs {
    dwt_ctrl: u32,
    cycles: u32,
    cycle_epoch: u32,
    pub(crate) itm: crate::itm::Itm,
    /// The Security Extension, which only RomFlash cores have.
    pub security: Option<Box<ScsSecurity>>,
    /// The MPU of the security state the core is not in.
    pub ns_mpu: crate::mpu::Mpu,
    /// See [`Self::may_be_pending`].
    #[serde(skip)]
    unchecked: Unchecked,
    vtor: u32,
    aircr_prigroup: u8,
    scr: u32,
    ccr: u32,
    shpr1: u32,
    shpr2: u32,
    shpr3: u32,
    /// SHCSR software-writable state: the enable (`*ENA`) and pended
    /// (`*PENDED`) bits only ([`SHCSR_WRITABLE`]). The `*ACT` bits are
    /// derived from [`Self::active`] on read.
    shcsr: u32,
    /// Configurable Fault Status Register (MMFSR | BFSR << 8 | UFSR << 16).
    /// Latched by fault delivery; W1C on the defined bits.
    cfsr: u32,
    /// HardFault Status Register (VECTTBL / FORCED / DEBUGEVT), W1C.
    hfsr: u32,
    /// MemManage / BusFault address registers. BFAR is latched by precise
    /// data BusFaults (F2, [`Self::latch_bfar`]); both stay software R/W.
    mmfar: u32,
    bfar: u32,
    /// Per-core nested active-exception stack (exception numbers, most
    /// recent on top). Source of ICSR.VECTACTIVE and SHCSR.*ACT.
    active: Vec<u16>,
    /// CPACR coprocessor access control. Only the fields of coprocessors
    /// that exist on RP2350 are retained — CP0 (GPIOC), CP4/CP5 (DCP),
    /// CP7 (RCP) and CP10/CP11 (FPU); every other bit is RAZ/WI, so an
    /// unassigned coprocessor always reads as "access denied". Reset value
    /// is 0 → every coprocessor disabled. Enforcement (NOCP) lives in the
    /// executor (`cpu::coproc::cp_enabled`, VFP gate in `cpu::execute`).
    cpacr: u32,
    /// FPCCR stores the common lazy state and Secure TS.
    fpccr: u32,
    /// FPCAR (bits [31:3]): address of the S0 slot of the extended frame
    /// whose FP area a lazy entry reserved (`PreserveFPState` target).
    /// Software R/W as well.
    fpcar: u32,
    /// FPDSCR: AHP / DN / FZ / RMode ([`FPDSCR_MASK`]); loaded into FPSCR
    /// when an FP instruction creates a new FP context.
    fpdscr: u32,
    /// PENDSV set-bit (programmable by ICSR.PENDSVSET / cleared by ICSR.PENDSVCLR).
    pendsv_set: bool,
    /// SysTick pending set-bit (ICSR.PENDSTSET / .PENDSTCLR, and the
    /// SysTick timer's 1 -> 0 transition with TICKINT).
    pendst_set: bool,
    /// NMI pending (ICSR.PENDNMISET / PENDNMICLR, RCP fault, EPPB
    /// NMI_MASK-routed IRQs).
    nmi_pending: bool,
    /// See [`Self::has_pend_edge`].
    pend_edge: bool,
    /// SysTick timer (SYST_CSR / RVR / CVR / CALIB at 0x010-0x01C).
    pub systick: crate::systick::SysTick,
    /// EPPB NMI_MASK0 / NMI_MASK1 (0xE008_0000 / 0xE008_0004): IRQs routed
    /// to this core's NMI input. Core-local like the rest of the SCS.
    nmi_mask: [u32; 2],
    sleepctrl: u32,
    /// Latched SYSRESETREQ for the system layer's core-local reset path.
    pub sysresetreq: bool,
}

// --- Register offsets within the 0xE000E000 SCS window -----------------------

pub(crate) const OFFSET_ICTR: u32 = 0x004;
const OFFSET_ICSR: u32 = 0xD04;
const OFFSET_VTOR: u32 = 0xD08;
const OFFSET_AIRCR: u32 = 0xD0C;
const OFFSET_SCR: u32 = 0xD10;
const OFFSET_CCR: u32 = 0xD14;
const OFFSET_SHPR1: u32 = 0xD18;
const OFFSET_SHPR2: u32 = 0xD1C;
const OFFSET_SHPR3: u32 = 0xD20;
const OFFSET_SHCSR: u32 = 0xD24;
const OFFSET_CFSR: u32 = 0xD28;
const OFFSET_HFSR: u32 = 0xD2C;
const OFFSET_MMFAR: u32 = 0xD34;
const OFFSET_BFAR: u32 = 0xD38;
/// FP context registers (ARMv8-M ARM D1.2 FPCCR / FPCAR / FPDSCR).
pub const OFFSET_FPCCR: u32 = 0xF34;
pub const OFFSET_FPCAR: u32 = 0xF38;
pub const OFFSET_FPDSCR: u32 = 0xF3C;

/// FPCCR bit definitions (ARMv8-M ARM FPCCR, Secure view of a Cortex-M33).
///
/// TS includes S16-S31 and clears the saved registers.
/// Modelled: ASPEN (bit 31, reset 1) gates the automatic CONTROL.FPCA
/// set + FPDSCR → FPSCR load in `ExecuteFPCheck`; LSPEN (bit 30, reset 1)
/// selects lazy FP context preservation (1) or eager stacking (0) at
/// exception entry. The lazy-save state is software R/W like on silicon:
/// LSPACT (a save is outstanding, at FPCAR) and the USER / THREAD /
/// HFRDY / MMRDY / BFRDY / MONRDY / SPLIMVIOL / UFRDY bits a lazy entry
/// captures from the interrupted context (ARMv8-M `UpdateFPCCR`) for the
/// permission and fault-escalation decisions of `PreserveFPState`.
/// S names the state that owns the saved registers, and SFRDY, CLRONRET,
/// CLRONRETS and LSPENS act as `cpu::v7m::security` describes.
pub use crate::cpu::v7m::fp_regs::{FPCAR_MASK, FPDSCR_MASK, fpccr};

/// ICSR (0xE000_ED04) status fields. VECTACTIVE and RETTOBASE come from
/// the per-core active stack ([`Scs::read`]); VECTPENDING / ISRPENDING
/// also need the NVIC and the core's BASEPRI / FAULTMASK and are filled
/// in by the CPU bus read (`crate::sysexc::icsr_status`). ISRPREEMPT is only defined in Debug
/// state (ARMv8-M D1.2: UNKNOWN otherwise), which is not modelled: RAZ.
pub mod icsr {
    pub const VECTACTIVE_MASK: u32 = 0x1FF;
    /// Handler mode with exactly one active exception. RAZ in Thread mode
    /// (architecturally UNKNOWN there; 0 is the reset value).
    pub const RETTOBASE: u32 = 1 << 11;
    pub const VECTPENDING_SHIFT: u32 = 12;
    pub const VECTPENDING_MASK: u32 = 0x1FF << VECTPENDING_SHIFT;
    pub const ISRPENDING: u32 = 1 << 22;
    pub const ISRPREEMPT: u32 = 1 << 23;
}

/// CFSR bit definitions (ARMv8-M ARM D1.2.7 CFSR: MMFSR `[7:0]`, BFSR `[15:8]`,
/// UFSR `[31:16]`). F1 latches UNDEFINSTR / INVSTATE / NOCP; F2 adds
/// PRECISERR / BFARVALID / IBUSERR / STKERR / UNSTKERR / UNALIGNED /
/// DIVBYZERO / STKOF. The MemManage bits, IMPRECISERR, LSPERR / MLSPERR
/// and INVPC are defined (W1C) but never latched yet.
pub mod cfsr {
    pub const IACCVIOL: u32 = 1 << 0;
    pub const DACCVIOL: u32 = 1 << 1;
    pub const MUNSTKERR: u32 = 1 << 3;
    pub const MSTKERR: u32 = 1 << 4;
    pub const MLSPERR: u32 = 1 << 5;
    pub const MMARVALID: u32 = 1 << 7;
    pub const IBUSERR: u32 = 1 << 8;
    pub const PRECISERR: u32 = 1 << 9;
    pub const IMPRECISERR: u32 = 1 << 10;
    pub const UNSTKERR: u32 = 1 << 11;
    pub const STKERR: u32 = 1 << 12;
    pub const LSPERR: u32 = 1 << 13;
    pub const BFARVALID: u32 = 1 << 15;
    pub const UNDEFINSTR: u32 = 1 << 16;
    pub const INVSTATE: u32 = 1 << 17;
    pub const INVPC: u32 = 1 << 18;
    pub const NOCP: u32 = 1 << 19;
    pub const STKOF: u32 = 1 << 20;
    pub const UNALIGNED: u32 = 1 << 24;
    pub const DIVBYZERO: u32 = 1 << 25;
    /// The BusFault status byte, which both security states share.
    pub const BFSR: u32 = 0xff00;
    /// Every architecturally defined CFSR bit (the W1C set). Reserved bits
    /// are RAZ/WI.
    pub const DEFINED: u32 = IACCVIOL
        | DACCVIOL
        | MUNSTKERR
        | MSTKERR
        | MLSPERR
        | MMARVALID
        | IBUSERR
        | PRECISERR
        | IMPRECISERR
        | UNSTKERR
        | STKERR
        | LSPERR
        | BFARVALID
        | UNDEFINSTR
        | INVSTATE
        | INVPC
        | NOCP
        | STKOF
        | UNALIGNED
        | DIVBYZERO;
}

/// RP2350 datasheet, SCR (0xE000_ED10), reset per core (§3.7.5).
/// SLEEPDEEPS keeps Non-secure code from SLEEPDEEP.
pub mod scr {
    pub const SLEEPONEXIT: u32 = 1 << 1;
    pub const SLEEPDEEP: u32 = 1 << 2;
    pub const SLEEPDEEPS: u32 = 1 << 3;
    pub const SEVONPEND: u32 = 1 << 4;
    pub const WRITABLE: u32 = SLEEPONEXIT | SLEEPDEEP | SLEEPDEEPS | SEVONPEND;
}

/// CCR bit definitions (ARMv8-M ARM CCR, Mainline without caches: DC / IC
/// / BP are RAZ/WI on the Cortex-M33).
pub mod ccr {
    /// Bit 0 (formerly NONBASETHRDENA) is RES1 on ARMv8-M.
    pub const RES1_BIT0: u32 = 1 << 0;
    pub const USERSETMPEND: u32 = 1 << 1;
    /// Trap every unaligned word / halfword access (UsageFault UNALIGNED).
    pub const UNALIGN_TRP: u32 = 1 << 3;
    /// Trap SDIV / UDIV by zero (UsageFault DIVBYZERO).
    pub const DIV_0_TRP: u32 = 1 << 4;
    /// Ignore precise data BusFaults at priority -1 / -2 (not modelled:
    /// storage only).
    pub const BFHFNMIGN: u32 = 1 << 8;
    /// STKALIGN, RES1 on ARMv8-M.
    pub const STKALIGN: u32 = 1 << 9;
    /// Ignore stack-limit violations at priority -1 / -2.
    pub const STKOFHFNMIGN: u32 = 1 << 10;
    /// Reset value: the RES1 bits only.
    pub const RESET: u32 = RES1_BIT0 | STKALIGN;
    /// Software-writable bits.
    pub const WRITABLE: u32 = USERSETMPEND | UNALIGN_TRP | DIV_0_TRP | BFHFNMIGN | STKOFHFNMIGN;
}

/// HFSR bit definitions (ARMv8-M ARM HFSR). All W1C.
pub mod hfsr {
    pub const VECTTBL: u32 = 1 << 1;
    pub const FORCED: u32 = 1 << 30;
    pub const DEBUGEVT: u32 = 1 << 31;
    pub const DEFINED: u32 = VECTTBL | FORCED | DEBUGEVT;
}

/// SHCSR bit definitions (ARMv8-M ARM SHCSR).
pub mod shcsr {
    pub const MEMFAULTACT: u32 = 1 << 0;
    pub const BUSFAULTACT: u32 = 1 << 1;
    pub const HARDFAULTACT: u32 = 1 << 2;
    pub const USGFAULTACT: u32 = 1 << 3;
    pub const SECUREFAULTACT: u32 = 1 << 4;
    pub const NMIACT: u32 = 1 << 5;
    pub const SVCALLACT: u32 = 1 << 7;
    pub const MONITORACT: u32 = 1 << 8;
    pub const PENDSVACT: u32 = 1 << 10;
    pub const SYSTICKACT: u32 = 1 << 11;
    pub const USGFAULTPENDED: u32 = 1 << 12;
    pub const MEMFAULTPENDED: u32 = 1 << 13;
    pub const BUSFAULTPENDED: u32 = 1 << 14;
    pub const SVCALLPENDED: u32 = 1 << 15;
    pub const MEMFAULTENA: u32 = 1 << 16;
    pub const BUSFAULTENA: u32 = 1 << 17;
    pub const USGFAULTENA: u32 = 1 << 18;
    pub const SECUREFAULTENA: u32 = 1 << 19;
    pub const SECUREFAULTPENDED: u32 = 1 << 20;
    pub const HARDFAULTPENDED: u32 = 1 << 21;
}

/// SHCSR bits software can write: the enable and pended bits. The `*ACT`
/// bits are a read-only reflection of the active-exception stack (a
/// deliberate simplification: ARMv8-M lets software write them, with
/// UNPREDICTABLE results when they disagree with the real active state).
pub const SHCSR_WRITABLE: u32 = shcsr::USGFAULTPENDED
    | shcsr::MEMFAULTPENDED
    | shcsr::BUSFAULTPENDED
    | shcsr::SVCALLPENDED
    | shcsr::MEMFAULTENA
    | shcsr::BUSFAULTENA
    | shcsr::USGFAULTENA;

/// SHPR implemented-bit masks: each priority byte keeps its upper nibble
/// (4 priority bits on RP2350, same as NVIC IPR); reserved bytes (SHPR1
/// SecureFault without Security Extension, SHPR2[23:0], SHPR3[15:8]) are
/// RAZ/WI.
const SHPR1_MASK: u32 = 0x00F0_F0F0;
const SHPR2_MASK: u32 = 0xF000_0000;
const SHPR3_MASK: u32 = 0xF0F0_00F0;
const OFFSET_CPACR: u32 = 0xD88;
const OFFSET_NSACR: u32 = 0xD8C;

// CPACR coprocessor access-control fields implemented on RP2350.
// ARMv8-M ARM (D1.2.x CPACR): CPn = bits [2n+1:2n]. RP2350 attaches CP0
// (GPIOC, [1:0]), CP4/CP5 (DCP, [11:8]), CP7 (RCP, [15:14]) and the FPU
// CP10/CP11 ([23:20]); the other fields are RAZ/WI.
const CPACR_IMPLEMENTED_MASK: u32 = 0x00F0_CF03;

// ICSR bit fields (ARMv8-M ARM B3.2.4)
const ICSR_PENDNMI_SET: u32 = 1 << 31;
// PENDNMICLR is architectural in ARMv8-M (unlike ARMv7-M, where bit 30 is
// reserved) and is listed in the RP2350 datasheet (M33: ICSR, Table 201,
// bit 30 "Allows the NMI exception pend state to be cleared"). A level NMI
// source (RCP fault, NMI_MASK-routed IRQ line) re-pends it on the next
// arbitration while asserted and NMI is not active (`Rp2350System`), so
// PENDNMICLR cannot permanently clear an RCP-fault NMI.
const ICSR_PENDNMI_CLR: u32 = 1 << 30;
const ICSR_PENDSV_SET: u32 = 1 << 28;
const ICSR_PENDSV_CLR: u32 = 1 << 27;
const ICSR_PENDST_SET: u32 = 1 << 26;
const ICSR_PENDST_CLR: u32 = 1 << 25;

// AIRCR: VECTKEY required on writes; PRIGROUP[10:8].
const AIRCR_VECTKEY_READ: u32 = 0xFA05_0000;
const AIRCR_VECTKEY_WRITE: u32 = 0x05FA_0000;
const AIRCR_VECTKEY_MASK: u32 = 0xFFFF_0000;
const AIRCR_SYSRESETREQ: u32 = 1 << 2;
const AIRCR_PRIGROUP_MASK: u32 = 0x7 << 8;

impl Default for Scs {
    fn default() -> Self {
        let mut scs = Self::one_state();
        scs.enable_security();
        scs
    }
}

impl Scs {
    /// The registers of one security state.
    fn one_state() -> Self {
        Self {
            security: None,
            unchecked: Unchecked::default(),
            ns_mpu: crate::mpu::Mpu::new(),
            dwt_ctrl: 0,
            cycles: 0,
            cycle_epoch: 0,
            itm: Default::default(),
            vtor: 0,
            aircr_prigroup: 0,
            scr: 0,
            ccr: ccr::RESET,
            shpr1: 0,
            shpr2: 0,
            shpr3: 0,
            shcsr: 0,
            cfsr: 0,
            hfsr: 0,
            mmfar: 0,
            bfar: 0,
            active: Vec::new(),
            cpacr: 0,
            fpccr: fpccr::RESET,
            fpcar: 0,
            fpdscr: 0,
            pendsv_set: false,
            pendst_set: false,
            nmi_pending: false,
            pend_edge: false,
            systick: crate::systick::new(),
            nmi_mask: [0; 2],
            sleepctrl: 2,
            sysresetreq: false,
        }
    }
}

impl Scs {
    pub(crate) fn cycles(&self, now: u64) -> u32 {
        if self.itm.trace && self.dwt_ctrl & 0x800001 == 1 {
            self.cycles
                .wrapping_add((now as u32).wrapping_sub(self.cycle_epoch))
        } else {
            self.cycles
        }
    }

    pub(crate) fn defer_cycles(&mut self, n: u64) {
        self.cycle_epoch = self.cycle_epoch.wrapping_add(n as u32);
    }

    pub(crate) fn dwt_control(&self) -> u32 {
        (4 << 28) | self.dwt_ctrl
    }

    // Settle elapsed processor time before changing either enable.
    pub(crate) fn write_trace(&mut self, addr: u32, value: u32, now: u64) {
        self.cycles = self.cycles(now);
        self.cycle_epoch = now as u32;
        match addr {
            0xe0001000 => self.dwt_ctrl = value & 0x8c0001,
            0xe0001004 => self.cycles = value,
            0xe000edfc => self.itm.trace = value & (1 << 24) != 0,
            _ => unreachable!(),
        }
    }

    /// Drain the host recording of software ITM packets. Recordings are excluded from snapshots.
    pub fn take_itm_packets(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.itm.packets)
    }

    pub fn new() -> Self {
        Self::default()
    }

    pub fn vtor(&self) -> u32 {
        self.vtor
    }

    pub fn scr(&self) -> u32 {
        self.scr
    }

    pub fn ccr(&self) -> u32 {
        self.ccr
    }

    pub fn shpr1(&self) -> u32 {
        self.shpr1
    }
    pub fn shpr2(&self) -> u32 {
        self.shpr2
    }
    pub fn shpr3(&self) -> u32 {
        self.shpr3
    }

    /// Full SHCSR read value: the stored enable / pended bits plus the
    /// `*ACT` bits derived from the active-exception stack.
    pub fn shcsr(&self) -> u32 {
        self.shcsr | self.active_bits(false)
    }

    /// True when the given SHCSR enable/pended bit is set (software-owned
    /// storage; see [`SHCSR_WRITABLE`]).
    pub fn shcsr_bit(&self, bit: u32) -> bool {
        self.shcsr & bit & SHCSR_WRITABLE != 0
    }

    /// Set or clear an SHCSR enable/pended bit (exception entry clears the
    /// pended state of the exception it takes).
    pub fn set_shcsr_bit(&mut self, bit: u32, value: bool) {
        let bit = bit & SHCSR_WRITABLE;
        self.unchecked = Unchecked(true);
        if value {
            self.shcsr |= bit;
        } else {
            self.shcsr &= !bit;
        }
    }

    pub fn cfsr(&self) -> u32 {
        self.cfsr
    }

    pub fn hfsr(&self) -> u32 {
        self.hfsr
    }

    pub fn mmfar(&self) -> u32 {
        self.mmfar
    }

    pub fn bfar(&self) -> u32 {
        self.bfar
    }

    /// Latch CFSR fault-cause bits (sticky until software W1Cs them).
    pub fn latch_cfsr(&mut self, bits: u32) {
        self.cfsr |= bits & cfsr::DEFINED;
    }

    /// Latch a precise data BusFault address: BFAR = `address` and
    /// CFSR.BFARVALID. BFAR keeps its value when software W1Cs BFARVALID
    /// (the address is then just stale, as on silicon).
    pub fn latch_bfar(&mut self, address: u32) {
        self.bfar = address;
        self.cfsr |= cfsr::BFARVALID;
    }

    /// Latch a MemManage data access violation address: MMFAR = `address`
    /// and CFSR.MMARVALID.
    pub fn latch_mmfar(&mut self, address: u32) {
        self.mmfar = address;
        self.cfsr |= cfsr::MMARVALID;
    }

    /// Latch HFSR bits (sticky until software W1Cs them).
    pub fn latch_hfsr(&mut self, bits: u32) {
        self.hfsr |= bits & hfsr::DEFINED;
    }

    /// Priority level (0..15, the implemented upper nibble) of the
    /// configurable system exception `exception_number` (4..=15) from
    /// SHPR1-3. Reserved slots and numbers outside 4..=15 read as 0.
    pub fn system_handler_priority(&self, exception_number: u16) -> u8 {
        if !(4..=15).contains(&exception_number) {
            return 0;
        }
        let idx = (exception_number - 4) as u32;
        let word = match idx / 4 {
            0 => self.shpr1,
            1 => self.shpr2,
            _ => self.shpr3,
        };
        ((word >> ((idx % 4) * 8)) as u8) >> 4
    }

    // --- Active-exception stack (per core) ---

    /// Exception numbers currently active, outermost first.
    pub fn active_stack(&self) -> &[u16] {
        &self.active
    }

    /// Top of the active stack (ICSR.VECTACTIVE); 0 in Thread mode.
    pub fn vectactive(&self) -> u16 {
        self.active.last().copied().unwrap_or(0) & !NON_SECURE_EXCEPTION
    }

    /// True while NMI (exception 2) is active on this core.
    pub fn nmi_active(&self) -> bool {
        self.active.contains(&2) || self.active.contains(&(2 | NON_SECURE_EXCEPTION))
    }

    pub fn push_active(&mut self, exception_number: u16) {
        self.active.push(exception_number);
    }

    pub fn pop_active(&mut self) -> Option<u16> {
        self.active.pop()
    }

    /// CPACR (retained CP0/4/5/7/10/11 access-control fields; others read 0).
    pub fn cpacr(&self) -> u32 {
        self.cpacr
    }

    /// FPCCR read value, including Secure TS.
    pub fn fpccr(&self) -> u32 {
        self.fpccr
    }

    /// FPCAR (the reserved S0 slot of the pending lazy save, or whatever
    /// software wrote).
    pub fn fpcar(&self) -> u32 {
        self.fpcar
    }

    /// ARMv8-M `UpdateFPCCR` for a lazy exception entry: FPCAR =
    /// `fpcar` (bits `[2:0]` dropped), LSPACT = 1 and the other lazy-state
    /// fields replaced by `capture` (USER / THREAD / *RDY / SPLIMVIOL, see
    /// `crate::sysexc`). ASPEN / LSPEN are kept.
    pub fn activate_lazy_fp(&mut self, fpcar: u32, capture: u32) {
        self.fpcar = fpcar & FPCAR_MASK;
        self.fpccr =
            (self.fpccr & !fpccr::LAZY_STATE) | fpccr::LSPACT | (capture & fpccr::LAZY_STATE);
    }

    /// Set / clear FPCCR.LSPACT alone (lazy save done or abandoned).
    pub fn set_lspact(&mut self, active: bool) {
        if active {
            self.fpccr |= fpccr::LSPACT;
        } else {
            self.fpccr &= !fpccr::LSPACT;
        }
    }

    /// FPDSCR (AHP / DN / FZ / RMode).
    pub fn fpdscr(&self) -> u32 {
        self.fpdscr
    }

    pub fn aircr_prigroup(&self) -> u8 {
        self.aircr_prigroup
    }

    pub fn pendsv_set(&self) -> bool {
        self.pendsv_set
    }

    pub fn pendst_set(&self) -> bool {
        self.pendst_set
    }

    /// True when any system exception has pending state: NMI, PendSV,
    /// SysTick or an SHCSR *PENDED bit. Cheap pre-check for the per-tick
    /// arbitration (enable bits are not consulted).
    #[inline(always)]
    pub fn any_system_exception_pending(&self) -> bool {
        self.pending_in_state() | self.security.as_ref().is_some_and(|s| s.any_pending())
    }

    /// Whether a system exception can be pending or has become pending since
    /// [`Self::note_nothing_pending`]. Evaluated after every instruction, so
    /// it is one flag that everything that can pend an exception sets.
    #[inline(always)]
    pub(crate) fn may_be_pending(&self) -> bool {
        debug_assert!(
            self.unchecked.0 || !self.any_system_exception_pending() && !self.has_pend_edge()
        );
        self.unchecked.0
    }

    /// To be called when no exception is pending and no edge is left.
    pub(crate) fn note_nothing_pending(&mut self) {
        self.unchecked = Unchecked(false);
    }

    fn pending_in_state(&self) -> bool {
        const PENDED: u32 = shcsr::USGFAULTPENDED
            | shcsr::MEMFAULTPENDED
            | shcsr::BUSFAULTPENDED
            | shcsr::SVCALLPENDED;
        self.nmi_pending | self.pendsv_set | self.pendst_set | (self.shcsr & PENDED != 0)
    }

    /// Whether NMI, PendSV or SysTick became pending since the last
    /// [`Self::take_pend_edge`] (SCR.SEVONPEND, like
    /// [`crate::nvic::Nvic::has_pend_edge`] for the external IRQs).
    ///
    /// Armv8-M words the rule for interrupts, the datasheet's SCR.SEVONPEND
    /// for "an event or interrupt". The asynchronous system exceptions are
    /// counted, because a missed event leaves firmware asleep while an extra
    /// one only repeats its wait loop. SHCSR-pended SVCall and faults are
    /// not. Neither choice is confirmed on silicon.
    #[inline(always)]
    pub fn has_pend_edge(&self) -> bool {
        self.pend_edge | self.security.as_ref().is_some_and(|s| s.ns.pend_edge)
    }

    pub fn take_pend_edge(&mut self) -> bool {
        std::mem::take(&mut self.pend_edge)
    }

    /// NMI pending state (ICSR.PENDNMISET).
    pub fn nmi_pending(&self) -> bool {
        self.nmi_pending
    }

    /// Pend / unpend NMI (RCP fault, NMI_MASK routing, exception entry).
    pub fn set_nmi_pending(&mut self, value: bool) {
        self.pend_edge |= value && !self.nmi_pending && !self.nmi_active();
        self.nmi_pending = value;
        self.unchecked = Unchecked(true);
    }

    /// Pend / unpend PendSV (exception entry clears it).
    pub fn set_pendsv(&mut self, value: bool) {
        self.pend_edge |= value && !self.pendsv_set && !self.active.contains(&14);
        self.pendsv_set = value;
        self.unchecked = Unchecked(true);
    }

    /// Pend / unpend SysTick (exception entry clears it).
    pub fn set_pendst(&mut self, value: bool) {
        self.pend_edge |= value && !self.pendst_set && !self.active.contains(&15);
        self.pendst_set = value;
        self.unchecked = Unchecked(true);
    }

    /// Group (preemption) priority of `priority` under AIRCR.PRIGROUP
    /// (ARMv8-M B3.9 ExecutionPriority / ComputeGroupPriority). `priority`
    /// is a 4-bit level (the implemented upper nibble of the 8-bit
    /// priority byte, RP2350) or a fixed negative priority (NMI / HardFault,
    /// returned unchanged). PRIGROUP = n splits the byte into group bits
    /// `[7:n+1]` and subpriority bits `[n:0]`; with 4 implemented bits,
    /// PRIGROUP 0-3 leaves every level a group priority, 4-6 fold 1-3
    /// low bits into the subpriority, and 7 makes every configurable
    /// priority group 0 (configurable exceptions never preempt each
    /// other).
    pub fn group_priority(&self, priority: i16) -> i16 {
        if priority < 0 {
            return priority;
        }
        let byte = (priority as u32) << 4;
        let sub_mask = (2u32 << self.aircr_prigroup) - 1;
        ((byte & !sub_mask & 0xFF) >> 4) as i16
    }

    // --- SysTick (per core) ---

    /// Advance SysTick to `now`, pending the SysTick exception for a
    /// 1 -> 0 transition with TICKINT set.
    pub fn systick_advance(&mut self, now: u64) {
        if self.systick.advance(now) > 0 && self.systick.tickint() {
            self.set_pendst(true);
        }
    }

    /// Software read of a SysTick register at tick `now` (clears
    /// COUNTFLAG on SYST_CSR).
    pub fn systick_read(&mut self, offset: u32, now: u64) -> u32 {
        self.systick_advance(now);
        self.systick.read(offset)
    }

    /// Software write of a SysTick register at tick `now`.
    pub fn systick_write(&mut self, offset: u32, value: u32, now: u64) {
        self.systick_advance(now);
        self.systick.write(offset, value);
    }

    // --- EPPB NMI_MASK (RP2350 §3.2.1, 0xE008_0000) ---

    /// NMI_MASK0 (IRQ 0-31) / NMI_MASK1 (IRQ 32-51).
    pub fn nmi_mask(&self, word: usize) -> u32 {
        self.nmi_mask.get(word).copied().unwrap_or(0)
    }

    /// NMI_MASK1:NMI_MASK0 as one IRQ bitmap (bit n = IRQ n).
    #[inline]
    pub fn nmi_mask_bits(&self) -> u64 {
        (self.nmi_mask[1] as u64) << 32 | self.nmi_mask[0] as u64
    }

    /// Read an EPPB register at `offset` (relative to 0xE008_0000).
    /// WIC acknowledgement follows the request without synchronizer latency.
    pub fn eppb_read(&self, offset: u32) -> u32 {
        match offset {
            0x0 => self.nmi_mask[0],
            0x4 => self.nmi_mask[1],
            0x8 => self.sleepctrl,
            _ => 0,
        }
    }

    /// Write an EPPB register. NMI_MASK1 keeps bits `[19:0]` (IRQ 32-51).
    pub fn eppb_write(&mut self, offset: u32, value: u32) {
        match offset {
            0x0 => self.nmi_mask[0] = value,
            0x4 => self.nmi_mask[1] = value & 0x000F_FFFF,
            0x8 => self.sleepctrl = value & 3 | (value & 2) << 1,
            _ => {}
        }
    }

    /// Read SCS register at `offset` (relative to 0xE000E000).
    pub fn read(&self, offset: u32) -> u32 {
        if let Some(security) = &self.security {
            if (0xDD0..=0xDE8).contains(&offset) {
                return security.sau.read(offset);
            }
            return self.secure_read(security, offset, self.common_read(offset));
        }
        self.common_read(offset)
    }

    /// The bits of a register that exist without the Security Extension.
    fn common_read(&self, offset: u32) -> u32 {
        match offset {
            0xdfc => u32::from(self.itm.trace) << 24,
            // INTLINESNUM counts 32-IRQ groups minus one.
            OFFSET_ICTR => (crate::nvic::NUM_IRQS as u32 - 1) / 32,
            OFFSET_ICSR => {
                let mut v = (self.vectactive() as u32) & icsr::VECTACTIVE_MASK;
                if self.active.len() == 1 {
                    v |= icsr::RETTOBASE;
                }
                if self.nmi_pending {
                    v |= ICSR_PENDNMI_SET;
                }
                if self.pendsv_set {
                    v |= ICSR_PENDSV_SET;
                }
                if self.pendst_set {
                    v |= ICSR_PENDST_SET;
                }
                v
            }
            OFFSET_VTOR => self.vtor,
            OFFSET_AIRCR => AIRCR_VECTKEY_READ | ((self.aircr_prigroup as u32) << 8),
            OFFSET_SCR => self.scr,
            OFFSET_CCR => self.ccr,
            OFFSET_SHPR1 => self.shpr1,
            OFFSET_SHPR2 => self.shpr2,
            OFFSET_SHPR3 => self.shpr3,
            OFFSET_SHCSR => self.shcsr(),
            OFFSET_CFSR => self.cfsr,
            OFFSET_HFSR => self.hfsr,
            OFFSET_MMFAR => self.mmfar,
            OFFSET_BFAR => self.bfar,
            // SysTick: side-effect-free view as of the last lazy advance
            // (a register access or the 1 -> 0 transition), so SYST_CVR /
            // COUNTFLAG may be stale by up to one period. The CPU bus
            // routes software reads through `systick_read`.
            crate::systick::SYST_CSR..=crate::systick::SYST_CALIB => self.systick.peek(offset),
            // CPACR: implemented access-control fields are retained and read
            // back; all other bits read as 0.
            OFFSET_CPACR => self.cpacr,
            OFFSET_FPCCR => self.fpccr,
            OFFSET_FPCAR => self.fpcar,
            OFFSET_FPDSCR => self.fpdscr,
            _ => 0,
        }
    }

    /// Write SCS register at `offset` (relative to 0xE000E000).
    /// Always returns `true` — anything in the SCS window is silently
    /// accepted by the MVP, even if it's not modelled.
    pub fn write(&mut self, offset: u32, value: u32) -> bool {
        if let Some(security) = &mut self.security {
            if (0xDD0..=0xDE8).contains(&offset) {
                security.sau.write(offset, value);
                return true;
            }
            Self::secure_write(security, offset, value);
        }
        match offset {
            OFFSET_ICSR => {
                // PENDNMI / PENDSV / PENDST set/clr bits — set has priority
                // if both are 1.
                if value & ICSR_PENDNMI_SET != 0 {
                    self.set_nmi_pending(true);
                } else if value & ICSR_PENDNMI_CLR != 0 {
                    self.set_nmi_pending(false);
                }
                if value & ICSR_PENDSV_SET != 0 {
                    self.set_pendsv(true);
                } else if value & ICSR_PENDSV_CLR != 0 {
                    self.set_pendsv(false);
                }
                if value & ICSR_PENDST_SET != 0 {
                    self.set_pendst(true);
                } else if value & ICSR_PENDST_CLR != 0 {
                    self.set_pendst(false);
                }
            }
            OFFSET_VTOR => {
                // VTOR must be 128-byte aligned on ARMv8-M (table size up to
                // 512 entries × 4 bytes). Mask off the low 7 bits.
                self.vtor = value & !0x7F;
            }
            OFFSET_AIRCR => {
                // Writes require VECTKEY = 0x05FA in [31:16].
                if value & AIRCR_VECTKEY_MASK != AIRCR_VECTKEY_WRITE {
                    return true;
                }
                self.aircr_prigroup = ((value & AIRCR_PRIGROUP_MASK) >> 8) as u8;
                if value & AIRCR_SYSRESETREQ != 0 {
                    self.sysresetreq = true;
                }
            }
            0xdfc => self.itm.trace = value & (1 << 24) != 0,
            OFFSET_SCR => self.scr = value & scr::WRITABLE,
            OFFSET_CCR => self.ccr = ccr::RESET | (value & ccr::WRITABLE),
            OFFSET_SHPR1 => self.shpr1 = value & SHPR1_MASK,
            OFFSET_SHPR2 => self.shpr2 = value & SHPR2_MASK,
            OFFSET_SHPR3 => self.shpr3 = value & SHPR3_MASK,
            // Enable / pended bits only; *ACT bits are derived (WI here).
            OFFSET_SHCSR => {
                self.shcsr = value & SHCSR_WRITABLE;
                self.unchecked = Unchecked(true);
            }
            // Fault status registers: write-one-to-clear.
            OFFSET_CFSR => self.cfsr &= !(value & cfsr::DEFINED),
            OFFSET_HFSR => self.hfsr &= !(value & hfsr::DEFINED),
            OFFSET_MMFAR => self.mmfar = value,
            OFFSET_BFAR => self.bfar = value,
            // SysTick writes need the virtual time of the write (the
            // counter is evaluated lazily from its last advance point), so
            // this tickless path ignores them rather than applying them at
            // a stale base; use `systick_write(offset, value, now)` (the
            // CPU bus path does).
            crate::systick::SYST_CSR | crate::systick::SYST_RVR | crate::systick::SYST_CVR => {}
            // CPACR: retain only the fields of coprocessors RP2350
            // implements (CP0/4/5/7/10/11) so firmware can enable them and
            // read the bits back. Unassigned fields are RAZ/WI.
            OFFSET_CPACR => self.cpacr = value & CPACR_IMPLEMENTED_MASK,
            OFFSET_FPCCR if self.security.is_some() => {
                self.fpccr = value & (fpccr::WRITABLE | fpccr::SECURITY);
            }
            OFFSET_FPCCR => self.fpccr = value & (fpccr::WRITABLE | fpccr::TS),
            OFFSET_FPCAR => self.fpcar = value & FPCAR_MASK,
            OFFSET_FPDSCR => self.fpdscr = value & FPDSCR_MASK,
            // Anything else inside the 4KB SCS window is silently absorbed.
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_inactive_to_pending_system_interrupts_latch() {
        for (number, bit) in [(2, 31), (14, 28), (15, 26)] {
            let mut scs = Scs::new();
            scs.push_active(number);
            scs.write(OFFSET_ICSR, 1 << bit);
            scs.pop_active();
            scs.write(OFFSET_ICSR, 1 << bit);
            assert!(!scs.has_pend_edge());
            scs.write(OFFSET_ICSR, 1 << (bit - 1));
            scs.write(OFFSET_ICSR, 1 << bit);
            assert!(scs.take_pend_edge());
            assert!(!scs.take_pend_edge());
        }
    }

    #[test]
    fn scr_masks_reserved_bits() {
        let mut scs = Scs::new();
        assert_eq!(scs.read(0xd10), 0);
        scs.write(0xd10, u32::MAX);
        assert_eq!(scs.read(0xd10), 0x1e);
        scs.write(0xd10, 0);
        assert_eq!(scs.read(0xd10), 0);
    }

    #[test]
    fn defaults_are_zero() {
        let scs = Scs::new();
        assert_eq!(scs.vtor(), 0);
        assert_eq!(scs.ccr(), ccr::RESET);
        assert_eq!(scs.shpr1(), 0);
        assert!(!scs.pendsv_set());
        assert!(!scs.pendst_set());
        assert!(!scs.sysresetreq);
    }

    #[test]
    fn vtor_alignment_is_128_bytes() {
        let mut scs = Scs::new();
        scs.write(OFFSET_VTOR, 0x2000_0180);
        assert_eq!(scs.read(OFFSET_VTOR), 0x2000_0180);
        // Unaligned bits masked off (128-byte alignment, low 7 bits).
        scs.write(OFFSET_VTOR, 0x2000_017F);
        assert_eq!(scs.read(OFFSET_VTOR), 0x2000_0100);
    }

    #[test]
    fn icsr_reports_vectactive_from_active_stack() {
        let mut scs = Scs::new();
        assert_eq!(scs.read(OFFSET_ICSR) & 0x1FF, 0);
        scs.push_active(16);
        assert_eq!(scs.read(OFFSET_ICSR) & 0x1FF, 16);
        scs.push_active(3);
        assert_eq!(scs.read(OFFSET_ICSR) & 0x1FF, 3);
        scs.pop_active();
        assert_eq!(scs.read(OFFSET_ICSR) & 0x1FF, 16);
    }

    #[test]
    fn icsr_pendsv_set_then_clear() {
        let mut scs = Scs::new();
        scs.write(OFFSET_ICSR, ICSR_PENDSV_SET);
        assert!(scs.pendsv_set());
        assert!(scs.read(OFFSET_ICSR) & ICSR_PENDSV_SET != 0);
        scs.write(OFFSET_ICSR, ICSR_PENDSV_CLR);
        assert!(!scs.pendsv_set());
    }

    #[test]
    fn icsr_pendst_set_then_clear() {
        let mut scs = Scs::new();
        scs.write(OFFSET_ICSR, ICSR_PENDST_SET);
        assert!(scs.pendst_set());
        scs.write(OFFSET_ICSR, ICSR_PENDST_CLR);
        assert!(!scs.pendst_set());
    }

    #[test]
    fn aircr_requires_vectkey() {
        let mut scs = Scs::new();
        // Bad VECTKEY: ignore.
        scs.write(OFFSET_AIRCR, 0x0000_0500);
        assert_eq!(scs.aircr_prigroup(), 0);
        // Good VECTKEY: PRIGROUP captured.
        scs.write(OFFSET_AIRCR, AIRCR_VECTKEY_WRITE | (0x5 << 8));
        assert_eq!(scs.aircr_prigroup(), 5);
        // Read-back exposes VECTKEY read pattern + PRIGROUP.
        let v = scs.read(OFFSET_AIRCR);
        assert_eq!(v & AIRCR_VECTKEY_MASK, AIRCR_VECTKEY_READ);
        assert_eq!((v >> 8) & 0x7, 0x5);
    }

    #[test]
    fn aircr_sysresetreq_latched() {
        let mut scs = Scs::new();
        scs.write(OFFSET_AIRCR, AIRCR_VECTKEY_WRITE | AIRCR_SYSRESETREQ);
        assert!(scs.sysresetreq);
    }

    #[test]
    fn shpr_round_trip() {
        let mut scs = Scs::new();
        scs.write(OFFSET_SHPR1, 0x0010_2030);
        scs.write(OFFSET_SHPR2, 0xA000_0000);
        scs.write(OFFSET_SHPR3, 0xD0E0_00B0);
        assert_eq!(scs.read(OFFSET_SHPR1), 0x0010_2030);
        assert_eq!(scs.read(OFFSET_SHPR2), 0xA000_0000);
        assert_eq!(scs.read(OFFSET_SHPR3), 0xD0E0_00B0);
    }

    #[test]
    fn shpr_low_nibbles_and_reserved_bytes_are_raz_wi() {
        let mut scs = Scs::new();
        scs.write(OFFSET_SHPR1, 0xFFFF_FFFF);
        scs.write(OFFSET_SHPR2, 0xFFFF_FFFF);
        scs.write(OFFSET_SHPR3, 0xFFFF_FFFF);
        // SHPR1: SecureFault, UsageFault, BusFault, MemManage.
        assert_eq!(scs.read(OFFSET_SHPR1), 0xF0F0_F0F0);
        // SHPR2: only SVCall [31:24].
        assert_eq!(scs.read(OFFSET_SHPR2), 0xF000_0000);
        // SHPR3: DebugMonitor [7:0], PendSV [23:16], SysTick [31:24].
        assert_eq!(scs.read(OFFSET_SHPR3), 0xF0F0_00F0);
    }

    #[test]
    fn system_handler_priority_maps_exception_numbers_to_shpr_bytes() {
        let mut scs = Scs::new();
        scs.write(OFFSET_SHPR1, 0x0030_2010); // MemManage=1 BusFault=2 UsageFault=3
        scs.write(OFFSET_SHPR2, 0x4000_0000); // SVCall=4
        scs.write(OFFSET_SHPR3, 0x7060_0050); // DebugMon=5 PendSV=6 SysTick=7
        assert_eq!(scs.system_handler_priority(4), 1);
        assert_eq!(scs.system_handler_priority(5), 2);
        assert_eq!(scs.system_handler_priority(6), 3);
        assert_eq!(scs.system_handler_priority(11), 4);
        assert_eq!(scs.system_handler_priority(12), 5);
        assert_eq!(scs.system_handler_priority(14), 6);
        assert_eq!(scs.system_handler_priority(15), 7);
        // Fixed-priority / out-of-range numbers are not SHPR-backed.
        assert_eq!(scs.system_handler_priority(3), 0);
        assert_eq!(scs.system_handler_priority(16), 0);
    }

    #[test]
    fn cfsr_latches_and_clears_w1c() {
        let mut scs = Scs::new();
        scs.latch_cfsr(cfsr::UNDEFINSTR | cfsr::NOCP);
        assert_eq!(scs.read(OFFSET_CFSR), cfsr::UNDEFINSTR | cfsr::NOCP);
        // Writing 0 changes nothing; ordinary writes cannot set bits.
        scs.write(OFFSET_CFSR, 0);
        assert_eq!(scs.cfsr(), cfsr::UNDEFINSTR | cfsr::NOCP);
        // W1C clears exactly the written bits.
        scs.write(OFFSET_CFSR, cfsr::NOCP | cfsr::INVSTATE);
        assert_eq!(scs.cfsr(), cfsr::UNDEFINSTR);
        scs.write(OFFSET_CFSR, 0xFFFF_FFFF);
        assert_eq!(scs.cfsr(), 0);
        // Reserved bits never latch.
        scs.latch_cfsr((1 << 2) | (1 << 21));
        assert_eq!(scs.cfsr(), 0);
    }

    #[test]
    fn hfsr_latches_and_clears_w1c() {
        let mut scs = Scs::new();
        scs.latch_hfsr(hfsr::FORCED | hfsr::VECTTBL);
        assert_eq!(scs.read(OFFSET_HFSR), hfsr::FORCED | hfsr::VECTTBL);
        scs.write(OFFSET_HFSR, hfsr::VECTTBL);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        scs.write(OFFSET_HFSR, 0);
        assert_eq!(scs.hfsr(), hfsr::FORCED);
        scs.write(OFFSET_HFSR, hfsr::FORCED);
        assert_eq!(scs.hfsr(), 0);
    }

    #[test]
    fn ccr_resets_to_res1_bits_and_keeps_only_writable_bits() {
        let mut scs = Scs::new();
        assert_eq!(scs.read(OFFSET_CCR), 0x0000_0201, "Cortex-M33 CCR reset");
        scs.write(OFFSET_CCR, 0);
        assert_eq!(scs.read(OFFSET_CCR), 0x0000_0201, "RES1 bits stay set");
        scs.write(OFFSET_CCR, 0xFFFF_FFFF);
        assert_eq!(
            scs.read(OFFSET_CCR),
            0x0000_0201
                | ccr::USERSETMPEND
                | ccr::UNALIGN_TRP
                | ccr::DIV_0_TRP
                | ccr::BFHFNMIGN
                | ccr::STKOFHFNMIGN,
            "DC/IC/BP (no caches) and reserved bits are RAZ/WI"
        );
        scs.write(OFFSET_CCR, ccr::DIV_0_TRP);
        assert_eq!(
            scs.ccr() & (ccr::DIV_0_TRP | ccr::UNALIGN_TRP),
            ccr::DIV_0_TRP
        );
    }

    #[test]
    fn precise_busfault_latches_bfar_and_bfarvalid() {
        let mut scs = Scs::new();
        scs.latch_cfsr(cfsr::PRECISERR);
        scs.latch_bfar(0x3000_0004);
        assert_eq!(scs.read(OFFSET_BFAR), 0x3000_0004);
        assert_eq!(scs.cfsr(), cfsr::PRECISERR | cfsr::BFARVALID);
        // W1C of BFARVALID leaves the (now stale) address in BFAR.
        scs.write(OFFSET_CFSR, cfsr::BFARVALID);
        assert_eq!(scs.cfsr(), cfsr::PRECISERR);
        assert_eq!(scs.bfar(), 0x3000_0004);
        // A later precise fault overwrites BFAR.
        scs.latch_bfar(0x3000_0100);
        assert_eq!(scs.bfar(), 0x3000_0100);
        assert!(scs.cfsr() & cfsr::BFARVALID != 0);
    }

    #[test]
    fn mmfar_bfar_are_plain_rw() {
        let mut scs = Scs::new();
        scs.write(OFFSET_MMFAR, 0x1234_5678);
        scs.write(OFFSET_BFAR, 0x8765_4321);
        assert_eq!(scs.read(OFFSET_MMFAR), 0x1234_5678);
        assert_eq!(scs.read(OFFSET_BFAR), 0x8765_4321);
    }

    #[test]
    fn shcsr_enable_and_pended_bits_are_writable_act_bits_are_not() {
        let mut scs = Scs::new();
        scs.write(OFFSET_SHCSR, 0xFFFF_FFFF);
        assert_eq!(
            scs.read(OFFSET_SHCSR),
            SHCSR_WRITABLE
                | shcsr::SECUREFAULTENA
                | shcsr::SECUREFAULTPENDED
                | shcsr::HARDFAULTPENDED
        );
        assert!(scs.shcsr_bit(shcsr::USGFAULTENA));
        assert!(scs.shcsr_bit(shcsr::SVCALLPENDED));
        scs.write(OFFSET_SHCSR, shcsr::USGFAULTENA);
        assert_eq!(scs.read(OFFSET_SHCSR), shcsr::USGFAULTENA);
        scs.set_shcsr_bit(shcsr::SVCALLPENDED, true);
        assert!(scs.shcsr_bit(shcsr::SVCALLPENDED));
        scs.set_shcsr_bit(shcsr::SVCALLPENDED, false);
        assert!(!scs.shcsr_bit(shcsr::SVCALLPENDED));
    }

    #[test]
    fn shcsr_act_bits_reflect_the_active_stack() {
        let mut scs = Scs::new();
        scs.write(OFFSET_SHCSR, shcsr::USGFAULTENA);
        scs.push_active(16); // an IRQ: no SHCSR bit
        assert_eq!(scs.read(OFFSET_SHCSR), shcsr::USGFAULTENA);
        scs.push_active(11);
        scs.push_active(6);
        scs.push_active(3);
        assert_eq!(
            scs.read(OFFSET_SHCSR),
            shcsr::USGFAULTENA | shcsr::SVCALLACT | shcsr::USGFAULTACT | shcsr::HARDFAULTACT
        );
        // Software writes to ACT bits are ignored (derived state).
        scs.write(OFFSET_SHCSR, shcsr::USGFAULTENA);
        assert!(scs.read(OFFSET_SHCSR) & shcsr::HARDFAULTACT != 0);
        scs.pop_active();
        scs.pop_active();
        assert_eq!(
            scs.read(OFFSET_SHCSR),
            shcsr::USGFAULTENA | shcsr::SVCALLACT
        );
        // ICSR.VECTACTIVE agrees with the same stack.
        assert_eq!(scs.read(OFFSET_ICSR) & 0x1FF, 11);
    }

    #[test]
    fn cpacr_cp10_cp11_round_trip() {
        let mut scs = Scs::new();
        // Reset value: FPU disabled.
        assert_eq!(scs.read(OFFSET_CPACR), 0);
        assert_eq!(scs.cpacr(), 0);
        // FPU enable pattern (CP10/CP11 full access = bits [23:20]).
        assert!(scs.write(OFFSET_CPACR, 0x00F0_0000));
        assert_eq!(scs.read(OFFSET_CPACR), 0x00F0_0000);
        assert_eq!(scs.cpacr(), 0x00F0_0000);
        // Writing 0 disables again.
        assert!(scs.write(OFFSET_CPACR, 0));
        assert_eq!(scs.read(OFFSET_CPACR), 0);
        // Fields of unassigned coprocessors are RAZ/WI; CP0/4/5/7 and
        // CP10/CP11 are retained.
        assert!(scs.write(OFFSET_CPACR, 0xFFFF_FFFF));
        assert_eq!(scs.read(OFFSET_CPACR), 0x00F0_CF03);
    }

    #[test]
    fn cpacr_retains_rp2350_coprocessor_fields_independently() {
        let mut scs = Scs::new();
        // CP0 GPIOC, CP4/CP5 DCP, CP7 RCP: each field round-trips alone.
        for cp in [0u32, 4, 5, 7] {
            for val in [0b00u32, 0b01, 0b10, 0b11] {
                assert!(scs.write(OFFSET_CPACR, val << (2 * cp)));
                assert_eq!(scs.cpacr(), val << (2 * cp), "CP{cp} = {val:02b}");
            }
        }
        // Unassigned coprocessors (CP1-3, CP6, CP8, CP9, CP12-15) are RAZ/WI.
        for cp in [1u32, 2, 3, 6, 8, 9, 12, 13, 14, 15] {
            assert!(scs.write(OFFSET_CPACR, 0b11 << (2 * cp)));
            assert_eq!(scs.cpacr(), 0, "CP{cp} must be RAZ/WI");
        }
    }

    #[test]
    fn fp_context_registers_reset_values() {
        let scs = Scs::new();
        // ASPEN = LSPEN = S = 1; LSPACT etc. 0.
        assert_eq!(scs.read(OFFSET_FPCCR), 0xC000_0004);
        assert_eq!(scs.fpccr(), fpccr::ASPEN | fpccr::LSPEN | fpccr::S);
        assert_eq!(scs.read(OFFSET_FPDSCR), 0);
        assert_eq!(scs.read(OFFSET_FPCAR), 0);
    }

    #[test]
    fn fpccr_keeps_the_enables_and_the_lazy_state_and_the_rest_is_raz_wi() {
        let mut scs = Scs::new();
        scs.write(OFFSET_FPCCR, 0);
        assert_eq!(scs.read(OFFSET_FPCCR), 0, "ASPEN / LSPEN clearable");
        scs.write(OFFSET_FPCCR, fpccr::ASPEN);
        assert_eq!(scs.read(OFFSET_FPCCR), fpccr::ASPEN);
        scs.write(OFFSET_FPCCR, fpccr::LSPEN);
        assert_eq!(scs.read(OFFSET_FPCCR), fpccr::LSPEN);
        // The lazy-save state (LSPACT and the USER / THREAD / *RDY /
        // SPLIMVIOL capture bits) is software R/W, as on silicon (an RTOS
        // may save / restore it).
        scs.write(OFFSET_FPCCR, 0xFFFF_FFFF);
        assert_eq!(scs.read(OFFSET_FPCCR), 0xFC00_07FF);
        for bit in [
            fpccr::LSPACT,
            fpccr::USER,
            fpccr::THREAD,
            fpccr::HFRDY,
            fpccr::MMRDY,
            fpccr::BFRDY,
            fpccr::MONRDY,
            fpccr::SPLIMVIOL,
            fpccr::UFRDY,
            fpccr::S,
            fpccr::SFRDY,
            fpccr::CLRONRETS,
            fpccr::CLRONRET,
            fpccr::LSPENS,
        ] {
            scs.write(OFFSET_FPCCR, bit);
            assert_eq!(scs.read(OFFSET_FPCCR), bit, "{bit:#x} must be R/W");
        }
    }

    #[test]
    fn lazy_fp_activation_records_fpcar_and_the_capture_bits() {
        let mut scs = Scs::new();
        scs.write(
            OFFSET_FPCCR,
            fpccr::RESET | fpccr::MONRDY | fpccr::SPLIMVIOL,
        );
        scs.activate_lazy_fp(0x2003_FF8C, fpccr::THREAD | fpccr::HFRDY | fpccr::BFRDY);
        assert_eq!(scs.fpcar(), 0x2003_FF88, "FPCAR.ADDRESS = frameptr[31:3]");
        // ASPEN / LSPEN kept; every lazy-state field replaced.
        assert_eq!(
            scs.fpccr(),
            fpccr::RESET | fpccr::LSPACT | fpccr::THREAD | fpccr::HFRDY | fpccr::BFRDY
        );
        scs.set_lspact(false);
        assert_eq!(
            scs.fpccr(),
            fpccr::RESET | fpccr::THREAD | fpccr::HFRDY | fpccr::BFRDY,
            "only LSPACT clears"
        );
    }

    #[test]
    fn fpdscr_keeps_ahp_dn_fz_rmode_only() {
        let mut scs = Scs::new();
        scs.write(OFFSET_FPDSCR, 0xFFFF_FFFF);
        assert_eq!(scs.read(OFFSET_FPDSCR), 0x07C0_0000);
        // RMode = RZ (0b11) alone.
        scs.write(OFFSET_FPDSCR, 0b11 << 22);
        assert_eq!(scs.fpdscr(), 0x00C0_0000);
        // NZCV / QC / cumulative flags / Armv8.1-M FZ16 never stick.
        scs.write(OFFSET_FPDSCR, 0xF800_009F | (1 << 19));
        assert_eq!(scs.fpdscr(), 0);
    }

    #[test]
    fn fpcar_is_doubleword_aligned_storage() {
        let mut scs = Scs::new();
        scs.write(OFFSET_FPCAR, 0x2003_FF8F);
        assert_eq!(scs.read(OFFSET_FPCAR), 0x2003_FF88);
        assert_eq!(scs.fpcar(), 0x2003_FF88);
    }

    #[test]
    fn unknown_offsets_are_silently_absorbed() {
        let mut scs = Scs::new();
        // ACTLR @ 0x008 — not modelled.
        assert!(scs.write(0x008, 0x7));
        assert_eq!(scs.read(0x008), 0);
    }

    #[test]
    fn icsr_pendnmi_set_and_clear() {
        let mut scs = Scs::new();
        assert!(!scs.nmi_pending());
        scs.write(OFFSET_ICSR, ICSR_PENDNMI_SET);
        assert!(scs.nmi_pending());
        assert_ne!(scs.read(OFFSET_ICSR) & ICSR_PENDNMI_SET, 0);
        // PENDNMICLR reads as 0 (write-only action).
        assert_eq!(scs.read(OFFSET_ICSR) & ICSR_PENDNMI_CLR, 0);
        // Set wins over clear in the same write.
        scs.write(OFFSET_ICSR, ICSR_PENDNMI_SET | ICSR_PENDNMI_CLR);
        assert!(scs.nmi_pending());
        scs.write(OFFSET_ICSR, ICSR_PENDNMI_CLR);
        assert!(!scs.nmi_pending());
        // Writing 0 changes nothing.
        scs.set_nmi_pending(true);
        scs.write(OFFSET_ICSR, 0);
        assert!(scs.nmi_pending());
    }

    #[test]
    fn aircr_read_value_and_endianness() {
        let mut scs = Scs::new();
        // VECTKEYSTAT 0xFA05, ENDIANNESS (bit 15) = 0 little endian.
        assert_eq!(scs.read(OFFSET_AIRCR), 0xFA05_0000);
        scs.write(OFFSET_AIRCR, AIRCR_VECTKEY_WRITE | (3 << 8) | (1 << 15));
        assert_eq!(scs.read(OFFSET_AIRCR), 0xFA05_0300);
        // A write with the read key (0xFA05) is ignored too.
        scs.write(OFFSET_AIRCR, 0xFA05_0700);
        assert_eq!(scs.aircr_prigroup(), 3);
    }

    #[test]
    fn group_priority_follows_prigroup_with_four_implemented_bits() {
        let mut scs = Scs::new();
        let set = |scs: &mut Scs, g: u32| scs.write(OFFSET_AIRCR, AIRCR_VECTKEY_WRITE | (g << 8));
        for g in 0..=3 {
            set(&mut scs, g);
            for p in 0..16 {
                assert_eq!(
                    scs.group_priority(p),
                    p,
                    "PRIGROUP {g}: no subpriority bits"
                );
            }
        }
        set(&mut scs, 4); // group [7:5], sub [4]
        assert_eq!(scs.group_priority(0b0011), 0b0010);
        assert_eq!(scs.group_priority(0b1111), 0b1110);
        set(&mut scs, 5); // group [7:6]
        assert_eq!(scs.group_priority(0b0111), 0b0100);
        set(&mut scs, 6); // group [7]
        assert_eq!(scs.group_priority(0b0111), 0);
        assert_eq!(scs.group_priority(0b1001), 0b1000);
        set(&mut scs, 7); // no group bits
        assert_eq!(scs.group_priority(15), 0);
        // Fixed negative priorities are untouched.
        assert_eq!(scs.group_priority(-1), -1);
        assert_eq!(scs.group_priority(-2), -2);
    }

    #[test]
    fn any_system_exception_pending_covers_every_pend_source() {
        let mut scs = Scs::new();
        assert!(!scs.any_system_exception_pending());
        scs.write(OFFSET_SHCSR, shcsr::USGFAULTENA | shcsr::MEMFAULTENA);
        assert!(!scs.any_system_exception_pending(), "enable bits only");
        for pend in [ICSR_PENDNMI_SET, ICSR_PENDSV_SET, ICSR_PENDST_SET] {
            scs.write(OFFSET_ICSR, pend);
            assert!(scs.any_system_exception_pending(), "{pend:#x}");
            scs.set_nmi_pending(false);
            scs.set_pendsv(false);
            scs.set_pendst(false);
            assert!(!scs.any_system_exception_pending());
        }
        for pended in [
            shcsr::USGFAULTPENDED,
            shcsr::MEMFAULTPENDED,
            shcsr::BUSFAULTPENDED,
            shcsr::SVCALLPENDED,
        ] {
            scs.set_shcsr_bit(pended, true);
            assert!(scs.any_system_exception_pending(), "{pended:#x}");
            scs.set_shcsr_bit(pended, false);
        }
    }

    #[test]
    fn eppb_nmi_mask_round_trip() {
        let mut scs = Scs::new();
        scs.eppb_write(0x0, 0xFFFF_FFFF);
        scs.eppb_write(0x4, 0xFFFF_FFFF);
        assert_eq!(scs.eppb_read(0x0), 0xFFFF_FFFF);
        assert_eq!(scs.eppb_read(0x4), 0x000F_FFFF, "IRQ 32-51 only");
        assert_eq!(scs.nmi_mask(1), 0x000F_FFFF);
        assert_eq!(scs.eppb_read(8), 2);
        scs.eppb_write(0x8, 0x1234);
        assert_eq!(scs.eppb_read(0x8), 0);
    }

    #[test]
    fn systick_registers_through_scs_and_tickint_pends() {
        use crate::systick::{SYST_CALIB, SYST_CSR, SYST_CVR, SYST_RVR, csr};
        let mut scs = Scs::new();
        scs.systick_write(SYST_RVR, 4, 0);
        scs.systick_write(SYST_CSR, csr::ENABLE | csr::CLKSOURCE, 0);
        assert_eq!(scs.read(SYST_RVR), 4);
        assert_eq!(scs.read(SYST_CALIB), crate::systick::SYST_CALIB_VALUE);
        // 1 -> 0 at tick 5 without TICKINT: COUNTFLAG only.
        scs.systick_advance(5);
        assert!(!scs.pendst_set());
        assert_ne!(scs.systick_read(SYST_CSR, 5) & csr::COUNTFLAG, 0);
        assert_eq!(scs.systick_read(SYST_CSR, 5) & csr::COUNTFLAG, 0);
        scs.systick_write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE, 5);
        assert_eq!(scs.systick.next_fire(), 10);
        scs.systick_advance(10);
        assert!(scs.pendst_set(), "TICKINT pends SysTick");
        assert_ne!(scs.read(OFFSET_ICSR) & ICSR_PENDST_SET, 0);
        scs.write(OFFSET_ICSR, ICSR_PENDST_CLR);
        assert!(!scs.pendst_set());
        assert_eq!(scs.systick_read(SYST_CVR, 12), 3);
    }

    #[test]
    fn tickless_systick_writes_are_ignored() {
        use crate::systick::{SYST_CSR, SYST_RVR, csr};
        let mut scs = Scs::new();
        // No virtual time for the write: applying it at the last advance
        // point (tick 0) would count ticks from before the enable.
        scs.write(SYST_RVR, 9);
        scs.write(SYST_CSR, csr::ENABLE | csr::TICKINT | csr::CLKSOURCE);
        assert_eq!(scs.read(SYST_RVR), 0);
        assert_eq!(scs.read(SYST_CSR), 0);
        assert_eq!(scs.systick.next_fire(), crate::systick::NEVER);
    }
}
