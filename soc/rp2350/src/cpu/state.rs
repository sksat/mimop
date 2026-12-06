use super::MainlineArch;
use super::profile::MainlineProfile;
use std::marker::PhantomData;

/// CPU execution mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecMode {
    Thread,
    Handler,
}

/// APSR (Application Program Status Register) flags for Cortex-M33.
///
/// Extends M0+ with Q (saturation) and `GE[3:0]` (SIMD/DSP).
// Match the concrete core's copy and comparison code (see the v6m extraction and DESIGN.md §10.13).
#[derive(Copy, Eq, Default)]
pub struct Apsr<P: MainlineProfile> {
    pub n: bool, // Negative
    pub z: bool, // Zero
    pub c: bool, // Carry
    pub v: bool, // Overflow
    pub q: bool, // Saturation (DSP)
    pub ge: u8,  // GE[3:0] (SIMD/DSP, lower 4 bits used)
    pub _profile: PhantomData<P>,
}

impl<P: MainlineProfile> Clone for Apsr<P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P: MainlineProfile> PartialEq for Apsr<P> {
    fn eq(&self, other: &Self) -> bool {
        self.n == other.n
            && self.z == other.z
            && self.c == other.c
            && self.v == other.v
            && self.q == other.q
            && self.ge == other.ge
    }
}

impl<P: MainlineProfile> std::fmt::Debug for Apsr<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Apsr")
            .field("n", &self.n)
            .field("z", &self.z)
            .field("c", &self.c)
            .field("v", &self.v)
            .field("q", &self.q)
            .field("ge", &self.ge)
            .finish()
    }
}

impl<P: MainlineProfile> Apsr<P> {
    /// Pack APSR flags into xPSR bits.
    ///
    /// Layout: `N[31]` `Z[30]` `C[29]` `V[28]` `Q[27]` — `GE[19:16]`
    pub fn to_xpsr_bits(self) -> u32 {
        let mut bits = 0u32;
        if self.n {
            bits |= 1 << 31;
        }
        if self.z {
            bits |= 1 << 30;
        }
        if self.c {
            bits |= 1 << 29;
        }
        if self.v {
            bits |= 1 << 28;
        }
        if self.q {
            bits |= 1 << 27;
        }
        bits |= ((self.ge & 0xF) as u32) << 16;
        bits
    }

    /// Unpack APSR flags from xPSR bits.
    pub fn from_xpsr_bits(bits: u32) -> Self {
        Self {
            n: bits & (1 << 31) != 0,
            z: bits & (1 << 30) != 0,
            c: bits & (1 << 29) != 0,
            v: bits & (1 << 28) != 0,
            q: bits & (1 << 27) != 0,
            ge: ((bits >> 16) & 0xF) as u8,
            _profile: PhantomData,
        }
    }

    /// Update N and Z flags based on a 32-bit result. C and V unchanged.
    pub fn update_nz(&mut self, result: u32) {
        self.n = result & 0x8000_0000 != 0;
        self.z = result == 0;
    }
}

/// Cortex-M33 register file.
///
/// Pure register state — no execution control. Owned by `CpuState`.
///
/// Differences from M0+:
/// - BASEPRI / FAULTMASK (ARMv8-M)
/// - CONTROL has 4 bits (nPRIV, SPSEL, FPCA, SFPA)
/// - Apsr includes Q flag and `GE[3:0]`
/// - ITSTATE tracks If-Then block progress
#[derive(Debug, Eq)]
#[repr(C)]
pub struct Registers<P: MainlineProfile> {
    pub r: [u32; 13], // R0-R12
    pub sp_main: u32,
    pub sp_process: u32,
    pub lr: u32,
    pub pc: u32,
    pub apsr: Apsr<P>,
    pub primask: bool,
    pub basepri: u8,     // 8-bit priority mask (upper 4 bits used on RP2350)
    pub faultmask: bool, // masks all exceptions except NMI
    pub control: u8,     // bit 0: nPRIV, bit 1: SPSEL, bit 2: FPCA, bit 3: SFPA
    pub mode: ExecMode,
    pub it_state: u8, // ITSTATE from EPSR (bits 26:25, 15:10)
    /// IPSR exception number (ARMv8-M `xPSR[8:0]`). 0 = Thread mode.
    /// Updated on exception entry/return so MRS / xPSR readers see the
    /// running exception number without depending on an out-of-band hook.
    pub exception_number: u16,
    /// EPSR.T (Thumb state). M-profile only executes Thumb code, so this is
    /// 1 in every sane state; it becomes 0 only when exception entry
    /// vectors to a handler address with bit 0 clear, or an exception
    /// return unstacks an xPSR with T=0. Executing any instruction with
    /// T=0 raises an INVSTATE UsageFault (see `mainline::execute`).
    pub epsr_t: bool,
    /// MSPLIM / PSPLIM stack-limit registers (ARMv8-M Mainline, fault step
    /// F2). Bits `[2:0]` are RES0. An SP write (instruction or exception
    /// stacking) that would take the MSP / PSP below its limit raises a
    /// UsageFault STKOF. With the Security Extension these are banked
    /// Secure / Non-secure; the emulator runs everything Secure and models
    /// one (the Secure) pair. Reset value 0 = no effective limit.
    pub msplim: u32,
    pub psplim: u32,
    /// FPv5-SP single-precision register file S0-S31.
    ///
    /// Stored as raw `u32` bit-patterns (not `f32`) so bit-exact
    /// load/store/VMOV preserve NaN payloads and signed zero. Arithmetic
    /// converts via `f32::from_bits` / `f32::to_bits` only at the point of
    /// computation (deferred to FPU step F1+). D0-D15 are not stored
    /// separately: each Dn is the little-endian view of the pair
    /// (`S[2n]`, `S[2n+1]`) (low word = even S). Helpers for the D view land
    /// with the first VFP double-handling instruction (F1+).
    pub s: [u32; 32],
    /// FPSCR — floating-point status and control register.
    ///
    /// Reset value 0 (NZCV cleared, RMode = RN, flush-to-zero off,
    /// default-NaN off). Only the implemented bits (`softfp::FPSCR_MASK`)
    /// are ever set: VMSR and the exception-return restore mask the rest.
    /// FPDSCR is not modelled: a new FP context (first FP instruction of a
    /// handler) keeps the current FPSCR instead of loading FPDSCR's
    /// AHP/DN/FZ/RMode defaults (KNOWN LIMITATION).
    pub fpscr: u32,
}

impl<P: MainlineProfile> Clone for Registers<P> {
    fn clone(&self) -> Self {
        Self {
            r: self.r,
            sp_main: self.sp_main,
            sp_process: self.sp_process,
            lr: self.lr,
            pc: self.pc,
            apsr: self.apsr,
            primask: self.primask,
            basepri: self.basepri,
            faultmask: self.faultmask,
            control: self.control,
            mode: self.mode,
            it_state: self.it_state,
            exception_number: self.exception_number,
            epsr_t: self.epsr_t,
            msplim: self.msplim,
            psplim: self.psplim,
            s: self.s,
            fpscr: self.fpscr,
        }
    }
}

impl<P: MainlineProfile> PartialEq for Registers<P> {
    fn eq(&self, other: &Self) -> bool {
        self.r == other.r
            && self.sp_main == other.sp_main
            && self.sp_process == other.sp_process
            && self.lr == other.lr
            && self.pc == other.pc
            && self.apsr == other.apsr
            && self.primask == other.primask
            && self.basepri == other.basepri
            && self.faultmask == other.faultmask
            && self.control == other.control
            && self.mode == other.mode
            && self.it_state == other.it_state
            && self.exception_number == other.exception_number
            && self.epsr_t == other.epsr_t
            && self.msplim == other.msplim
            && self.psplim == other.psplim
            && self.s == other.s
            && self.fpscr == other.fpscr
    }
}

impl<P: MainlineProfile> Default for Registers<P> {
    fn default() -> Self {
        Self {
            r: [0; 13],
            sp_main: 0,
            sp_process: 0,
            lr: 0,
            pc: 0,
            apsr: Apsr::default(),
            primask: false,
            basepri: 0,
            faultmask: false,
            control: 0,
            mode: ExecMode::Thread,
            it_state: 0,
            exception_number: 0,
            epsr_t: true,
            s: [0; 32],
            fpscr: 0,
            msplim: 0,
            psplim: 0,
        }
    }
}

impl<P: MainlineProfile> Registers<P> {
    /// Get the active stack pointer value.
    pub fn sp(&self) -> u32 {
        if self.mode == ExecMode::Handler || self.control & 0x02 == 0 {
            self.sp_main
        } else {
            self.sp_process
        }
    }

    /// True when the active stack pointer is MSP (Handler mode, or Thread
    /// mode with CONTROL.SPSEL = 0).
    pub fn sp_is_main(&self) -> bool {
        self.mode == ExecMode::Handler || self.control & 0x02 == 0
    }

    /// Stack limit guarding the MSP (`main`) or the PSP.
    pub fn sp_limit(&self, main: bool) -> u32 {
        if P::ARCH == MainlineArch::V7EM {
            0
        } else if main {
            self.msplim
        } else {
            self.psplim
        }
    }

    /// Set the active stack pointer value.
    pub fn set_sp(&mut self, value: u32) {
        if self.mode == ExecMode::Handler || self.control & 0x02 == 0 {
            self.sp_main = value;
        } else {
            self.sp_process = value;
        }
    }

    /// Read a register by number (0-15).
    /// R13 = SP (active), R14 = LR, R15 = PC.
    #[inline(always)]
    pub fn read_reg(&self, reg: u8) -> u32 {
        match reg {
            0..=12 => self.r[reg as usize],
            13 => self.sp(),
            14 => self.lr,
            15 => self.pc,
            _ => invalid_register(reg),
        }
    }

    /// Write a register by number (0-15).
    #[inline(always)]
    pub fn write_reg(&mut self, reg: u8, value: u32) {
        match reg {
            0..=12 => self.r[reg as usize] = value,
            13 => self.set_sp(value),
            14 => self.lr = value,
            15 => self.pc = value,
            _ => invalid_register(reg),
        }
    }

    /// Architectural PC value: current instruction address + 4.
    pub fn architectural_pc(&self) -> u32 {
        self.pc.wrapping_add(4)
    }

    /// Base address for PC-relative loads (LDR Rd, `[PC, #imm]`).
    pub fn literal_base_pc(&self) -> u32 {
        self.architectural_pc() & !3
    }

    /// Pack xPSR for exception stacking.
    ///
    /// Layout:
    ///   `[31:28]` NZCV
    ///   `[27]`    Q
    ///   `[26:25]` `ITSTATE[1:0]`
    ///   `[24]`    T (EPSR.T, `epsr_t`)
    ///   `[19:16]` `GE[3:0]`
    ///   `[15:10]` `ITSTATE[7:2]`
    ///   `[8:0]`   exception number (IPSR — packed in from `self.exception_number`)
    pub fn xpsr(&self) -> u32 {
        let mut v = self.apsr.to_xpsr_bits();
        if self.epsr_t {
            v |= 1 << 24; // EPSR.T
        }
        // Pack ITSTATE: bits [1:0] → xPSR[26:25], bits [7:2] → xPSR[15:10]
        let it = self.it_state as u32;
        v |= (it & 0x03) << 25; // ITSTATE[1:0] → bits 26:25
        v |= ((it >> 2) & 0x3F) << 10; // ITSTATE[7:2] → bits 15:10
        v |= (self.exception_number as u32) & 0x1FF; // IPSR[8:0]
        v
    }

    /// Restore APSR and ITSTATE from xPSR value (exception unstacking).
    pub fn restore_xpsr(&mut self, xpsr: u32) {
        self.apsr = Apsr::from_xpsr_bits(xpsr);
        // Unpack ITSTATE: xPSR[26:25] → bits [1:0], xPSR[15:10] → bits [7:2]
        let it_lo = (xpsr >> 25) & 0x03;
        let it_hi = (xpsr >> 10) & 0x3F;
        self.it_state = ((it_hi << 2) | it_lo) as u8;
        // Unpack IPSR — restored from stack frame so nested-return preserves
        // the outer exception number.
        self.exception_number = (xpsr & 0x1FF) as u16;
        // EPSR.T: a stacked T=0 makes the returned-to instruction raise
        // INVSTATE (ARMv8-M ExceptionReturn restores EPSR verbatim).
        self.epsr_t = xpsr & (1 << 24) != 0;
    }
}

// --- board::Registers trait implementation ---

const REG_NAMES: [&str; 13] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12",
];

/// Names for S0..S31. Defined as a runtime constant so `iter_entries()` can
/// hand out the same `&'static str` table without per-call formatting.
const FPU_REG_NAMES: [&str; 32] = [
    "s0", "s1", "s2", "s3", "s4", "s5", "s6", "s7", "s8", "s9", "s10", "s11", "s12", "s13", "s14",
    "s15", "s16", "s17", "s18", "s19", "s20", "s21", "s22", "s23", "s24", "s25", "s26", "s27",
    "s28", "s29", "s30", "s31",
];

#[cold]
#[inline(never)]
fn invalid_register(reg: u8) -> ! {
    panic!("invalid register number: {}", reg)
}

impl<P: MainlineProfile> essiun_core::board::Registers for Registers<P> {
    fn get(&self, name: &str) -> Option<essiun_core::board::RegValue> {
        use essiun_core::board::RegValue;
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "sp" | "r13" => Some(RegValue::U32(self.sp())),
            "lr" | "r14" => Some(RegValue::U32(self.lr)),
            "pc" | "r15" => Some(RegValue::U32(self.pc)),
            "xpsr" => Some(RegValue::U32(self.xpsr())),
            "primask" => Some(RegValue::U32(u32::from(self.primask))),
            "basepri" => Some(RegValue::U32(u32::from(self.basepri))),
            "faultmask" => Some(RegValue::U32(u32::from(self.faultmask))),
            "control" => Some(RegValue::U32(u32::from(self.control))),
            "it_state" | "itstate" => Some(RegValue::U32(u32::from(self.it_state))),
            "fpscr" => Some(RegValue::U32(self.fpscr)),
            _ => {
                // S0..S31 (FPv5-SP single-precision registers).
                if let Some(idx_str) = name.strip_prefix('s') {
                    let idx = idx_str.parse::<usize>().ok()?;
                    if idx < 32 {
                        return Some(RegValue::U32(self.s[idx]));
                    }
                    return None;
                }
                // R0..R12.
                let idx = name.strip_prefix('r')?.parse::<usize>().ok()?;
                if idx < 13 {
                    Some(RegValue::U32(self.r[idx]))
                } else {
                    None
                }
            }
        }
    }

    fn iter_entries(&self) -> Vec<essiun_core::board::RegEntry> {
        use essiun_core::board::{RegEntry, RegValue};
        // 13 GPRs + sp/lr/pc/xpsr + primask/basepri/faultmask/control/it_state + 32 FPU + fpscr = 55
        let mut entries = Vec::with_capacity(55);
        for (i, name) in REG_NAMES.iter().enumerate() {
            entries.push(RegEntry {
                name,
                value: RegValue::U32(self.r[i]),
            });
        }
        entries.push(RegEntry {
            name: "sp",
            value: RegValue::U32(self.sp()),
        });
        entries.push(RegEntry {
            name: "lr",
            value: RegValue::U32(self.lr),
        });
        entries.push(RegEntry {
            name: "pc",
            value: RegValue::U32(self.pc),
        });
        entries.push(RegEntry {
            name: "xpsr",
            value: RegValue::U32(self.xpsr()),
        });
        entries.push(RegEntry {
            name: "primask",
            value: RegValue::U32(u32::from(self.primask)),
        });
        entries.push(RegEntry {
            name: "basepri",
            value: RegValue::U32(u32::from(self.basepri)),
        });
        entries.push(RegEntry {
            name: "faultmask",
            value: RegValue::U32(u32::from(self.faultmask)),
        });
        entries.push(RegEntry {
            name: "control",
            value: RegValue::U32(u32::from(self.control)),
        });
        entries.push(RegEntry {
            name: "it_state",
            value: RegValue::U32(u32::from(self.it_state)),
        });
        for (i, name) in FPU_REG_NAMES.iter().enumerate() {
            entries.push(RegEntry {
                name,
                value: RegValue::U32(self.s[i]),
            });
        }
        entries.push(RegEntry {
            name: "fpscr",
            value: RegValue::U32(self.fpscr),
        });
        entries
    }

    fn arch_name(&self) -> &'static str {
        // Distinct from the RP2040 Cortex-M0+ ("ARM") so consumers (Web UI,
        // CLI assertion DSL, snapshot diagnostics) can tell a Cortex-M33 +
        // FPv5-SP snapshot apart from a Cortex-M0+ one by string alone.
        "ARMv8-M"
    }

    fn pc_byte_addr(&self) -> u32 {
        self.pc
    }
}

/// Cortex-M33 CPU state.
///
/// Contains the register file plus execution control state.
#[derive(Debug, Default, Eq)]
pub struct CpuState<P: MainlineProfile> {
    /// Register file.
    pub reg: Registers<P>,
    /// Set by WFE instruction, consumed by system-level handler.
    pub wfe_requested: bool,
    /// Set by WFI instruction, consumed by the system layer, which puts the
    /// core to sleep until a WFI wakeup event (ARMv8-M B2.1.3).
    pub wfi_requested: bool,
    /// Set by SEV instruction, consumed by system-level handler.
    pub sev_requested: bool,
    pub coproc: P::CoprocState,
    /// Local exclusive monitor (ARMv8-M B7.2 / "Synchronization and
    /// semaphores"). `None` = Open Access; `Some(tag)` = Exclusive Access
    /// for the tagged address/size, set by LDREX{B,H}/LDAEX{B,H}.
    /// STREX{B,H}/STLEX{B,H} succeed only on an exact address+size match
    /// and always return the monitor to Open Access; CLREX, exception
    /// entry and exception return clear it too.
    pub local_monitor: Option<ExclusiveTag>,
}

impl<P: MainlineProfile> Clone for CpuState<P> {
    fn clone(&self) -> Self {
        Self {
            reg: self.reg.clone(),
            wfe_requested: self.wfe_requested,
            wfi_requested: self.wfi_requested,
            sev_requested: self.sev_requested,
            coproc: self.coproc.clone(),
            local_monitor: self.local_monitor,
        }
    }
}

impl<P: MainlineProfile> PartialEq for CpuState<P> {
    fn eq(&self, other: &Self) -> bool {
        self.reg == other.reg
            && self.wfe_requested == other.wfe_requested
            && self.wfi_requested == other.wfi_requested
            && self.sev_requested == other.sev_requested
            && self.coproc == other.coproc
            && self.local_monitor == other.local_monitor
    }
}

/// Address + size tagged by a load-exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExclusiveTag {
    pub addr: u32,
    pub size: u8,
}

impl<P: MainlineProfile> std::ops::Deref for CpuState<P> {
    type Target = Registers<P>;
    fn deref(&self) -> &Registers<P> {
        &self.reg
    }
}

impl<P: MainlineProfile> std::ops::DerefMut for CpuState<P> {
    fn deref_mut(&mut self) -> &mut Registers<P> {
        &mut self.reg
    }
}

// ---------------------------------------------------------------------------
// CpuSnapshot impl for PropertyCheck evaluation (runner-only)
// ---------------------------------------------------------------------------

impl<P: MainlineProfile> essiun_core::isa_spec::CpuSnapshot for CpuState<P> {
    fn pc_byte_addr(&self) -> u64 {
        self.reg.pc as u64
    }

    fn gpr(&self, index: usize) -> Option<u64> {
        if index < 13 {
            Some(self.reg.r[index] as u64)
        } else if index == 14 {
            Some(self.reg.lr as u64)
        } else {
            None
        }
    }

    fn flag(&self, id: u8) -> Option<bool> {
        match id {
            0 => Some(self.reg.apsr.n),
            1 => Some(self.reg.apsr.z),
            2 => Some(self.reg.apsr.c),
            3 => Some(self.reg.apsr.v),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cpu::mainline::test_profile::TestProfile;
    type Apsr = super::Apsr<TestProfile>;
    type CpuState = super::CpuState<TestProfile>;

    #[test]
    fn default_state() {
        let s = CpuState::default();
        assert_eq!(s.pc, 0);
        assert_eq!(s.sp(), 0);
        assert_eq!(s.mode, ExecMode::Thread);
        assert!(!s.primask);
        assert_eq!(s.basepri, 0);
        assert!(!s.faultmask);
        assert_eq!(s.it_state, 0);
    }

    #[test]
    fn sp_uses_msp_in_thread_default() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        assert_eq!(s.sp(), 0x20040000);
    }

    #[test]
    fn sp_uses_psp_when_spsel_set() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        s.reg.control = 0x02;
        assert_eq!(s.sp(), 0x20030000);
    }

    #[test]
    fn sp_uses_msp_in_handler_regardless_of_spsel() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        s.reg.control = 0x02;
        s.reg.mode = ExecMode::Handler;
        assert_eq!(s.sp(), 0x20040000);
    }

    #[test]
    fn read_write_reg() {
        let mut s = CpuState::default();
        s.write_reg(0, 42);
        assert_eq!(s.read_reg(0), 42);
        s.write_reg(12, 0xFF);
        assert_eq!(s.read_reg(12), 0xFF);
        s.write_reg(13, 0x20040000);
        assert_eq!(s.read_reg(13), 0x20040000);
        s.write_reg(14, 0xDEAD);
        assert_eq!(s.read_reg(14), 0xDEAD);
        s.write_reg(15, 0x1000);
        assert_eq!(s.read_reg(15), 0x1000);
    }

    #[test]
    fn architectural_pc_is_plus_4() {
        let mut s = CpuState::default();
        s.reg.pc = 0x20000000;
        assert_eq!(s.architectural_pc(), 0x20000004);
    }

    #[test]
    fn xpsr_nzcv_q_ge_roundtrip() {
        let mut s = CpuState::default();
        s.reg.apsr = Apsr {
            n: true,
            z: false,
            c: true,
            v: false,
            q: true,
            ge: 0b1010,
            ..Default::default()
        };
        let xpsr = s.xpsr();
        assert_ne!(xpsr & (1 << 31), 0); // N
        assert_eq!(xpsr & (1 << 30), 0); // Z
        assert_ne!(xpsr & (1 << 29), 0); // C
        assert_eq!(xpsr & (1 << 28), 0); // V
        assert_ne!(xpsr & (1 << 27), 0); // Q
        assert_ne!(xpsr & (1 << 24), 0); // T
        assert_eq!((xpsr >> 16) & 0xF, 0b1010); // GE

        s.reg.apsr = Apsr::default();
        s.restore_xpsr(xpsr);
        assert!(s.apsr.n);
        assert!(!s.apsr.z);
        assert!(s.apsr.c);
        assert!(!s.apsr.v);
        assert!(s.apsr.q);
        assert_eq!(s.apsr.ge, 0b1010);
    }

    #[test]
    fn xpsr_itstate_roundtrip() {
        let mut s = CpuState::default();

        // Test with non-zero low bits: ITSTATE = 0b10110111
        // bits[1:0]=0b11 → xPSR[26:25], bits[7:2]=0b101101 → xPSR[15:10]
        s.reg.it_state = 0b1011_0111;
        let xpsr = s.xpsr();

        let it_lo = (xpsr >> 25) & 0x03;
        let it_hi = (xpsr >> 10) & 0x3F;
        assert_eq!(it_lo, 0b11);
        assert_eq!(it_hi, 0b101101);

        s.reg.it_state = 0;
        s.restore_xpsr(xpsr);
        assert_eq!(s.it_state, 0b1011_0111);

        // Also test with all bits set
        s.reg.it_state = 0xFF;
        let xpsr2 = s.xpsr();
        s.reg.it_state = 0;
        s.restore_xpsr(xpsr2);
        assert_eq!(s.it_state, 0xFF);
    }

    #[test]
    fn fpu_register_file_defaults_to_zero() {
        let s = CpuState::default();
        // S0-S31 all reset to 0.
        assert_eq!(s.reg.s, [0u32; 32]);
        // FPSCR resets to 0 (PoC assumption).
        assert_eq!(s.reg.fpscr, 0);
    }

    #[test]
    fn fpu_registers_hold_raw_bit_patterns() {
        let mut s = CpuState::default();
        // Bit-exact storage must preserve NaN payloads and signed zero
        // (no f32 round-trip that could canonicalise NaNs or -0.0).
        s.reg.s[0] = 0x7FC0_0001; // a signalling/payload-bearing NaN pattern
        s.reg.s[1] = 0x8000_0000; // -0.0
        s.reg.s[31] = 0xDEAD_BEEF;
        s.reg.fpscr = 1 << 31; // FPSCR.N set
        assert_eq!(s.reg.s[0], 0x7FC0_0001);
        assert_eq!(s.reg.s[1], 0x8000_0000);
        assert_eq!(s.reg.s[31], 0xDEAD_BEEF);
        assert_eq!(s.reg.fpscr, 1 << 31);
    }

    #[test]
    fn registers_trait_get_gprs_case_insensitive() {
        use essiun_core::board::{RegValue, Registers as _};
        let mut s = CpuState::default();
        s.reg.r[0] = 0x1111_2222;
        s.reg.r[7] = 0xAABB_CCDD;
        s.reg.r[12] = 0xDEAD_BEEF;
        s.reg.sp_main = 0x2004_0000;
        s.reg.lr = 0x0000_BEEF;
        s.reg.pc = 0x2000_1234;

        // Lower-case and upper-case both resolve.
        assert_eq!(s.reg.get("r0"), Some(RegValue::U32(0x1111_2222)));
        assert_eq!(s.reg.get("R0"), Some(RegValue::U32(0x1111_2222)));
        assert_eq!(s.reg.get("r7"), Some(RegValue::U32(0xAABB_CCDD)));
        assert_eq!(s.reg.get("R12"), Some(RegValue::U32(0xDEAD_BEEF)));
        assert_eq!(s.reg.get("sp"), Some(RegValue::U32(0x2004_0000)));
        assert_eq!(s.reg.get("SP"), Some(RegValue::U32(0x2004_0000)));
        assert_eq!(s.reg.get("r13"), Some(RegValue::U32(0x2004_0000)));
        assert_eq!(s.reg.get("lr"), Some(RegValue::U32(0x0000_BEEF)));
        assert_eq!(s.reg.get("pc"), Some(RegValue::U32(0x2000_1234)));
        assert_eq!(s.reg.get("xpsr"), Some(RegValue::U32(s.reg.xpsr())));
        assert_eq!(s.reg.get("XPSR"), Some(RegValue::U32(s.reg.xpsr())));

        // Unknown register is None.
        assert_eq!(s.reg.get("nope"), None);
        assert_eq!(s.reg.get("r13_no"), None);
        assert_eq!(s.reg.get("r99"), None);
    }

    #[test]
    fn registers_trait_get_masks_and_control() {
        use essiun_core::board::{RegValue, Registers as _};
        let mut s = CpuState::default();
        s.reg.primask = true;
        s.reg.basepri = 0xF0;
        s.reg.faultmask = true;
        s.reg.control = 0b1011;
        s.reg.it_state = 0xCA; // Arbitrary ITSTATE byte.

        assert_eq!(s.reg.get("primask"), Some(RegValue::U32(1)));
        assert_eq!(s.reg.get("PRIMASK"), Some(RegValue::U32(1)));
        assert_eq!(s.reg.get("basepri"), Some(RegValue::U32(0xF0)));
        assert_eq!(s.reg.get("BasePri"), Some(RegValue::U32(0xF0)));
        assert_eq!(s.reg.get("faultmask"), Some(RegValue::U32(1)));
        assert_eq!(s.reg.get("control"), Some(RegValue::U32(0b1011)));
        // it_state has both snake_case and concatenated spellings.
        assert_eq!(s.reg.get("it_state"), Some(RegValue::U32(0xCA)));
        assert_eq!(s.reg.get("itstate"), Some(RegValue::U32(0xCA)));
        assert_eq!(s.reg.get("IT_STATE"), Some(RegValue::U32(0xCA)));

        // Defaults are zero, not "absent".
        let z = CpuState::default();
        assert_eq!(z.reg.get("primask"), Some(RegValue::U32(0)));
        assert_eq!(z.reg.get("faultmask"), Some(RegValue::U32(0)));
        assert_eq!(z.reg.get("basepri"), Some(RegValue::U32(0)));
        assert_eq!(z.reg.get("control"), Some(RegValue::U32(0)));
        assert_eq!(z.reg.get("it_state"), Some(RegValue::U32(0)));
    }

    #[test]
    fn registers_trait_get_fpu_bit_exact() {
        use essiun_core::board::{RegValue, Registers as _};
        let mut s = CpuState::default();
        // Bit-exact storage — NaN payload, -0.0 preserved.
        s.reg.s[0] = 0x1234_5678;
        s.reg.s[1] = 0x7FC0_0001; // qNaN with payload
        s.reg.s[16] = 0x8000_0000; // -0.0
        s.reg.s[31] = 0xCAFE_BABE;
        s.reg.fpscr = 0x1234_5678;

        assert_eq!(s.reg.get("s0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(s.reg.get("S0"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(s.reg.get("s1"), Some(RegValue::U32(0x7FC0_0001)));
        assert_eq!(s.reg.get("s16"), Some(RegValue::U32(0x8000_0000)));
        assert_eq!(s.reg.get("s31"), Some(RegValue::U32(0xCAFE_BABE)));
        assert_eq!(s.reg.get("S31"), Some(RegValue::U32(0xCAFE_BABE)));
        assert_eq!(s.reg.get("fpscr"), Some(RegValue::U32(0x1234_5678)));
        assert_eq!(s.reg.get("FPSCR"), Some(RegValue::U32(0x1234_5678)));

        // Out of range and non-numeric suffix.
        assert_eq!(s.reg.get("s32"), None);
        assert_eq!(s.reg.get("sX"), None);
    }

    #[test]
    fn registers_trait_iter_entries_schema_pinned() {
        use essiun_core::board::Registers as _;
        let s = CpuState::default();
        let names: Vec<&'static str> = s.reg.iter_entries().iter().map(|e| e.name).collect();
        // Fixed schema for future drift detection. Order matters: web UI /
        // CLI consumers may rely on it.
        let expected = [
            "r0",
            "r1",
            "r2",
            "r3",
            "r4",
            "r5",
            "r6",
            "r7",
            "r8",
            "r9",
            "r10",
            "r11",
            "r12",
            "sp",
            "lr",
            "pc",
            "xpsr",
            "primask",
            "basepri",
            "faultmask",
            "control",
            "it_state",
            "s0",
            "s1",
            "s2",
            "s3",
            "s4",
            "s5",
            "s6",
            "s7",
            "s8",
            "s9",
            "s10",
            "s11",
            "s12",
            "s13",
            "s14",
            "s15",
            "s16",
            "s17",
            "s18",
            "s19",
            "s20",
            "s21",
            "s22",
            "s23",
            "s24",
            "s25",
            "s26",
            "s27",
            "s28",
            "s29",
            "s30",
            "s31",
            "fpscr",
        ];
        assert_eq!(names, expected);
    }

    #[test]
    fn registers_trait_iter_entries_values_match_get() {
        use essiun_core::board::Registers as _;
        let mut s = CpuState::default();
        s.reg.r[5] = 0x55_5555;
        s.reg.lr = 0xAA_AAAA;
        s.reg.pc = 0xBB_BBBB;
        s.reg.primask = true;
        s.reg.basepri = 0x40;
        s.reg.s[3] = 0xDEAD_BEEF;
        s.reg.fpscr = 0xFEED_FACE;

        for entry in s.reg.iter_entries() {
            let got = s
                .reg
                .get(entry.name)
                .expect("schema entry should be gettable");
            assert_eq!(got, entry.value, "mismatch on {}", entry.name);
        }
    }

    #[test]
    fn registers_trait_arch_name_is_arm() {
        use essiun_core::board::Registers as _;
        let s = CpuState::default();
        assert_eq!(s.reg.arch_name(), "ARMv8-M");
    }

    #[test]
    fn apsr_update_nz() {
        let mut apsr = Apsr {
            c: true,
            q: true,
            ..Default::default()
        };
        apsr.update_nz(0);
        assert!(apsr.z);
        assert!(!apsr.n);
        assert!(apsr.c); // unchanged
        assert!(apsr.q); // unchanged

        apsr.update_nz(0x80000000);
        assert!(!apsr.z);
        assert!(apsr.n);
    }
}
