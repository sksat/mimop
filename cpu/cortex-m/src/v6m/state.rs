use std::marker::PhantomData;

use super::V6mProfile;

/// CPU execution mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ExecMode {
    Thread,
    Handler,
}

/// APSR (Application Program Status Register) flags.
#[derive(Clone, Copy, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct Apsr<P: V6mProfile> {
    pub n: bool, // Negative
    pub z: bool, // Zero
    pub c: bool, // Carry
    pub v: bool, // Overflow
    /// The only carrier of the profile type: `Registers<P>` and `CpuState<P>`
    /// reach it through `apsr`, so all three stay zero-cost and layout-identical.
    pub _profile: PhantomData<P>,
}

impl<P: V6mProfile> PartialEq for Apsr<P> {
    fn eq(&self, other: &Self) -> bool {
        self.n == other.n && self.z == other.z && self.c == other.c && self.v == other.v
    }
}

impl<P: V6mProfile> std::fmt::Debug for Apsr<P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Apsr")
            .field("n", &self.n)
            .field("z", &self.z)
            .field("c", &self.c)
            .field("v", &self.v)
            .finish()
    }
}

impl<P: V6mProfile> Apsr<P> {
    /// Pack APSR flags into the upper bits of xPSR (bits `[31:28]`).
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
        bits
    }

    /// Unpack APSR flags from xPSR bits.
    pub fn from_xpsr_bits(bits: u32) -> Self {
        Self {
            n: bits & (1 << 31) != 0,
            z: bits & (1 << 30) != 0,
            c: bits & (1 << 29) != 0,
            v: bits & (1 << 28) != 0,
            _profile: PhantomData,
        }
    }

    /// Update N and Z flags based on a 32-bit result. C and V unchanged.
    pub fn update_nz(&mut self, result: u32) {
        self.n = result & 0x80000000 != 0;
        self.z = result == 0;
    }
}

/// Cortex-M0+ register file.
///
/// Pure register state — no execution control. Owned by `CpuState`.
///
/// Layout:
/// - `r[0..=12]`: General-purpose registers R0-R12
/// - SP is stored as MSP/PSP; `sp()` returns the active one based on CONTROL.SPSEL and mode
/// - `lr`: Link Register (R14)
/// - `pc`: Program Counter (R15) — stores current instruction address
#[derive(Debug, Eq, serde::Serialize, serde::Deserialize)]
pub struct Registers<P: V6mProfile> {
    pub r: [u32; 13], // R0-R12
    pub sp_main: u32,
    pub sp_process: u32,
    pub lr: u32,
    pub pc: u32,
    pub apsr: Apsr<P>,
    pub primask: bool,
    pub control: u8, // bit 0: nPRIV, bit 1: SPSEL
    pub mode: ExecMode,
    pub ipsr: u8,
    pub epsr_t: bool,
}

impl<P: V6mProfile> Clone for Registers<P> {
    fn clone(&self) -> Self {
        Self {
            r: self.r,
            sp_main: self.sp_main,
            sp_process: self.sp_process,
            lr: self.lr,
            pc: self.pc,
            apsr: self.apsr,
            primask: self.primask,
            control: self.control,
            mode: self.mode,
            ipsr: self.ipsr,
            epsr_t: self.epsr_t,
        }
    }
}

impl<P: V6mProfile> PartialEq for Registers<P> {
    fn eq(&self, other: &Self) -> bool {
        self.r == other.r
            && self.sp_main == other.sp_main
            && self.sp_process == other.sp_process
            && self.lr == other.lr
            && self.pc == other.pc
            && self.apsr == other.apsr
            && self.primask == other.primask
            && self.control == other.control
            && self.mode == other.mode
            && self.ipsr == other.ipsr
            && self.epsr_t == other.epsr_t
    }
}

impl<P: V6mProfile> Default for Registers<P> {
    fn default() -> Self {
        Self {
            r: [0; 13],
            sp_main: 0,
            sp_process: 0,
            lr: 0,
            pc: 0,
            apsr: Apsr::default(),
            primask: false,
            control: 0,
            mode: ExecMode::Thread,
            ipsr: 0,
            epsr_t: true,
        }
    }
}

impl<P: V6mProfile> Registers<P> {
    /// Get the active stack pointer value.
    pub fn sp(&self) -> u32 {
        if self.mode == ExecMode::Handler || self.control & 0x02 == 0 {
            self.sp_main
        } else {
            self.sp_process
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
    pub fn read_reg(&self, reg: u8) -> u32 {
        match reg {
            0..=12 => self.r[reg as usize],
            13 => self.sp(),
            14 => self.lr,
            15 => self.pc,
            _ => panic!("invalid register number: {}", reg),
        }
    }

    /// Write a register by number (0-15).
    pub fn write_reg(&mut self, reg: u8, value: u32) {
        match reg {
            0..=12 => self.r[reg as usize] = value,
            13 => self.set_sp(value),
            14 => self.lr = value,
            15 => self.pc = value,
            _ => panic!("invalid register number: {}", reg),
        }
    }

    /// Architectural PC value: current instruction address + 4.
    pub fn architectural_pc(&self) -> u32 {
        self.pc.wrapping_add(4)
    }

    /// Base address for PC-relative loads (`LDR Rd, [PC, #imm]`).
    pub fn literal_base_pc(&self) -> u32 {
        self.architectural_pc() & !3
    }

    /// Pack xPSR for exception stacking.
    pub fn xpsr(&self) -> u32 {
        self.apsr.to_xpsr_bits() | ((self.epsr_t as u32) << 24) | self.ipsr as u32
    }

    /// Restore APSR from xPSR value (exception unstacking).
    pub fn restore_xpsr(&mut self, xpsr: u32) {
        self.apsr = Apsr::from_xpsr_bits(xpsr);
        self.ipsr = (xpsr & 0x3f) as u8;
        self.epsr_t = xpsr & (1 << 24) != 0;
        self.mode = if self.ipsr == 0 {
            ExecMode::Thread
        } else {
            ExecMode::Handler
        };
    }
}

// --- board::Registers trait implementation ---

const REG_NAMES: [&str; 13] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12",
];

impl<P: V6mProfile> essiun_core::board::Registers for Registers<P> {
    fn get(&self, name: &str) -> Option<essiun_core::board::RegValue> {
        use essiun_core::board::RegValue;
        let name = name.to_ascii_lowercase();
        match name.as_str() {
            "sp" | "r13" => Some(RegValue::U32(self.sp())),
            "lr" | "r14" => Some(RegValue::U32(self.lr)),
            "pc" | "r15" => Some(RegValue::U32(self.pc)),
            "xpsr" => Some(RegValue::U32(self.xpsr())),
            _ => {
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
        let mut entries = Vec::with_capacity(17);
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
        entries
    }

    fn arch_name(&self) -> &'static str {
        "ARM"
    }

    fn pc_byte_addr(&self) -> u32 {
        self.pc
    }
}

/// Cortex-M0+ CPU state.
///
/// Contains the register file (`reg`) plus execution control state.
#[derive(Debug, Default, Eq, serde::Serialize, serde::Deserialize)]
pub struct CpuState<P: V6mProfile> {
    /// Register file.
    pub reg: Registers<P>,
    /// Instruction requests consumed after execution by the SoC.
    pub requests: u8,
    /// Address of the branch that performed an exception return; used as the
    /// HardFault return address when that return is rejected.
    pub exc_return_pc: u32,
}

impl<P: V6mProfile> CpuState<P> {
    /// Request WFE handling after instruction execution.
    pub const WFE_REQUEST: u8 = 1 << 0;
    /// Request SEV handling after instruction execution.
    pub const SEV_REQUEST: u8 = 1 << 1;
    /// Request WFI handling after instruction execution.
    pub const WFI_REQUEST: u8 = 1 << 2;
    /// Request SVC handling after instruction execution.
    pub const SVC_REQUEST: u8 = 1 << 3;
    /// BX and POP{pc} alone may request exception return.
    pub const EXC_RETURN_REQUEST: u8 = 1 << 4;
    /// The embedding SoC must reconsider Thread access permissions after MSR CONTROL.
    pub const PRIVILEGE_REQUEST: u8 = 1 << 5;

    /// Whether any bits in `request` are pending.
    pub fn has_request(&self, request: u8) -> bool {
        self.requests & request != 0
    }

    /// Set request bits for post-instruction handling.
    pub fn set_request(&mut self, request: u8) {
        self.requests |= request;
    }

    /// Set or clear request bits for post-instruction handling.
    pub fn update_request(&mut self, request: u8, enabled: bool) {
        if enabled {
            self.set_request(request);
        } else {
            self.requests &= !request;
        }
    }

    /// Consume all pending post-instruction requests.
    pub fn take_requests(&mut self) -> u8 {
        std::mem::take(&mut self.requests)
    }
    pub fn has_requests(&self) -> bool {
        self.requests != 0
    }
}

impl<P: V6mProfile> Clone for CpuState<P> {
    fn clone(&self) -> Self {
        Self {
            reg: self.reg.clone(),
            requests: self.requests,
            exc_return_pc: self.exc_return_pc,
        }
    }
}

impl<P: V6mProfile> PartialEq for CpuState<P> {
    fn eq(&self, other: &Self) -> bool {
        self.reg == other.reg
            && self.requests == other.requests
            && self.exc_return_pc == other.exc_return_pc
    }
}

// Convenience delegation: CpuState proxies all register access to self.reg.
// This allows existing code to call cpu.r, cpu.pc etc. through Deref.
impl<P: V6mProfile> std::ops::Deref for CpuState<P> {
    type Target = Registers<P>;
    fn deref(&self) -> &Registers<P> {
        &self.reg
    }
}

impl<P: V6mProfile> std::ops::DerefMut for CpuState<P> {
    fn deref_mut(&mut self) -> &mut Registers<P> {
        &mut self.reg
    }
}

// ---------------------------------------------------------------------------
// CpuSnapshot impl for PropertyCheck evaluation (runner-only)
// ---------------------------------------------------------------------------

impl<P: V6mProfile> essiun_core::isa_spec::CpuSnapshot for CpuState<P> {
    fn pc_byte_addr(&self) -> u64 {
        self.reg.pc as u64
    }

    fn gpr(&self, index: usize) -> Option<u64> {
        if index < 13 {
            Some(self.reg.r[index] as u64)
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
    use crate::v6m::CortexM0Plus;

    type Apsr = super::Apsr<CortexM0Plus>;
    type Registers = super::Registers<CortexM0Plus>;
    type CpuState = super::CpuState<CortexM0Plus>;

    #[test]
    fn default_state() {
        let s = CpuState::default();
        assert_eq!(s.pc, 0);
        assert_eq!(s.sp(), 0);
        assert_eq!(s.mode, ExecMode::Thread);
        assert!(!s.primask);
    }

    // Thread mode defaults to MSP (SPSEL=0)
    #[test]
    fn sp_uses_msp_in_thread_default() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        assert_eq!(s.sp(), 0x20040000);
    }

    // Thread mode with SPSEL=1 uses PSP
    #[test]
    fn sp_uses_psp_when_spsel_set() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        s.reg.control = 0x02;
        assert_eq!(s.sp(), 0x20030000);
    }

    // Handler mode always uses MSP, even when SPSEL=1
    #[test]
    fn sp_uses_msp_in_handler_regardless_of_spsel() {
        let mut s = CpuState::default();
        s.reg.sp_main = 0x20040000;
        s.reg.sp_process = 0x20030000;
        s.reg.control = 0x02;
        s.reg.mode = ExecMode::Handler;
        assert_eq!(s.sp(), 0x20040000);
    }

    // read_reg/write_reg cover R0-R12, SP(R13), LR(R14), PC(R15)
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
    fn literal_base_pc_is_word_aligned() {
        let mut s = CpuState::default();
        s.reg.pc = 0x20000002;
        assert_eq!(s.literal_base_pc(), 0x20000004);
    }

    #[test]
    fn xpsr_roundtrip() {
        let mut s = CpuState::default();
        s.reg.apsr = Apsr {
            n: true,
            z: false,
            c: true,
            v: false,
            ..Default::default()
        };
        let xpsr = s.xpsr();
        assert_eq!(xpsr & (1 << 31), 1 << 31); // N
        assert_eq!(xpsr & (1 << 30), 0); // Z
        assert_eq!(xpsr & (1 << 29), 1 << 29); // C
        assert_eq!(xpsr & (1 << 28), 0); // V
        assert_eq!(xpsr & (1 << 24), 1 << 24); // T

        s.reg.apsr = Apsr::default();
        s.restore_xpsr(xpsr);
        assert!(s.apsr.n);
        assert!(!s.apsr.z);
        assert!(s.apsr.c);
        assert!(!s.apsr.v);
    }

    #[test]
    fn apsr_update_nz() {
        let mut apsr = Apsr {
            c: true,
            ..Default::default()
        };
        apsr.update_nz(0);
        assert!(apsr.z);
        assert!(!apsr.n);
        assert!(apsr.c);

        apsr.update_nz(0x80000000);
        assert!(!apsr.z);
        assert!(apsr.n);
        assert!(apsr.c);
    }

    // Deref allows accessing reg fields directly through CpuState
    #[test]
    fn deref_access() {
        let mut s = CpuState::default();
        s.r[0] = 42; // via DerefMut
        assert_eq!(s.r[0], 42); // via Deref
        s.pc = 0x1000;
        assert_eq!(s.pc, 0x1000);
    }

    // --- board::Registers trait tests ---

    fn sample_regs() -> Registers {
        let mut reg = Registers::default();
        reg.r[0] = 42;
        reg.r[12] = 0xDEAD;
        reg.sp_main = 0x2004_0000;
        reg.lr = 0x0000_0101;
        reg.pc = 0x1000_0000;
        reg.apsr = Apsr {
            n: true,
            z: true,
            c: false,
            v: false,
            ..Default::default()
        };
        reg
    }

    #[test]
    fn trait_get_gpr() {
        use essiun_core::board::{RegValue, Registers as _};
        let reg = sample_regs();
        assert_eq!(reg.get("r0"), Some(RegValue::U32(42)));
        assert_eq!(reg.get("r12"), Some(RegValue::U32(0xDEAD)));
    }

    #[test]
    fn trait_get_case_insensitive() {
        use essiun_core::board::{RegValue, Registers as _};
        let reg = sample_regs();
        assert_eq!(reg.get("R0"), Some(RegValue::U32(42)));
        assert_eq!(reg.get("SP"), Some(RegValue::U32(0x2004_0000)));
        assert_eq!(reg.get("PC"), Some(RegValue::U32(0x1000_0000)));
    }

    #[test]
    fn trait_get_aliases() {
        use essiun_core::board::Registers as _;
        let reg = sample_regs();
        assert_eq!(reg.get("r13"), reg.get("sp"));
        assert_eq!(reg.get("r14"), reg.get("lr"));
        assert_eq!(reg.get("r15"), reg.get("pc"));
    }

    #[test]
    fn trait_get_xpsr() {
        use essiun_core::board::{RegValue, Registers as _};
        let reg = sample_regs();
        let xpsr = reg.xpsr();
        assert_eq!(reg.get("xpsr"), Some(RegValue::U32(xpsr)));
    }

    #[test]
    fn trait_get_unknown() {
        use essiun_core::board::Registers as _;
        let reg = sample_regs();
        assert_eq!(reg.get("x0"), None);
        assert_eq!(reg.get("sreg"), None);
        assert_eq!(reg.get("r16"), None);
    }

    #[test]
    fn trait_iter_entries_count() {
        use essiun_core::board::Registers as _;
        let reg = sample_regs();
        assert_eq!(reg.iter_entries().len(), 17); // r0-r12 + sp + lr + pc + xpsr
    }

    #[test]
    fn trait_pc_byte_addr() {
        use essiun_core::board::Registers as _;
        let reg = sample_regs();
        assert_eq!(reg.pc_byte_addr(), 0x1000_0000);
    }

    #[test]
    fn trait_arch_name() {
        use essiun_core::board::Registers as _;
        let reg = sample_regs();
        assert_eq!(reg.arch_name(), "ARM");
    }
}
