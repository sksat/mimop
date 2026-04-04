//! RP2350 SoC top-level system.
//!
//! Dual-architecture: each core slot holds either ARM Cortex-M33 or
//! RISC-V Hazard3, selected at construction time via `ArchSel`.
//! See DESIGN.md §10.9.

use essiun_core::time::Tick;

use crate::uart::Uart;

/// Per-core architecture selection (OTP ARCHSEL bit0=core0, bit1=core1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    Arm,
    RiscV,
}

/// Architecture selection for both cores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchSel {
    pub core0: Arch,
    pub core1: Arch,
}

impl Default for ArchSel {
    fn default() -> Self {
        Self {
            core0: Arch::Arm,
            core1: Arch::Arm,
        }
    }
}

/// CPU core slot — either ARM Cortex-M33 or RISC-V Hazard3.
///
/// ARM variant now holds the Cortex-M33 CPU state (Phase R-1).
/// RISC-V variant is still a placeholder (Phase R-1.5).
#[derive(Debug)]
pub enum CpuCore {
    /// ARM Cortex-M33 (ARMv8-M, Thumb-2, NVIC with 52 IRQ / 4-bit priority).
    Arm(crate::cpu::CpuState),
    /// RISC-V Hazard3 (RV32IMAC + Xh3, custom interrupt controller).
    RiscV,
}

/// RP2350 SoC system.
///
/// Skeleton for Phase R-0. CPU execution, bus fabric, and most peripherals
/// are stubs — only the structure and BoardSystem wiring are in place.
pub struct Rp2350System {
    pub core0: CpuCore,
    pub core1: CpuCore,
    pub uart0: Uart,
    pub uart1: Uart,
    current_tick: Tick,
    halted: bool,
    halt_reason: Option<String>,
}

impl Rp2350System {
    pub fn new() -> Self {
        Self::with_arch(ArchSel::default())
    }

    pub fn with_arch(arch: ArchSel) -> Self {
        let core0 = match arch.core0 {
            Arch::Arm => CpuCore::Arm(crate::cpu::CpuState::default()),
            Arch::RiscV => CpuCore::RiscV,
        };
        let core1 = match arch.core1 {
            Arch::Arm => CpuCore::Arm(crate::cpu::CpuState::default()),
            Arch::RiscV => CpuCore::RiscV,
        };
        Self {
            core0,
            core1,
            uart0: Uart::new(),
            uart1: Uart::new(),
            current_tick: Tick::ZERO,
            halted: false,
            halt_reason: None,
        }
    }

    pub fn current_tick(&self) -> Tick {
        self.current_tick
    }

    pub fn is_halted(&self) -> bool {
        self.halted
    }

    pub fn halt_reason(&self) -> Option<&str> {
        self.halt_reason.as_deref()
    }
}

impl Default for Rp2350System {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_arm_arm() {
        let sys = Rp2350System::new();
        assert!(matches!(sys.core0, CpuCore::Arm(_)));
        assert!(matches!(sys.core1, CpuCore::Arm(_)));
    }

    #[test]
    fn riscv_riscv() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::RiscV,
            core1: Arch::RiscV,
        });
        assert!(matches!(sys.core0, CpuCore::RiscV));
        assert!(matches!(sys.core1, CpuCore::RiscV));
    }

    #[test]
    fn mixed_arm_riscv() {
        let sys = Rp2350System::with_arch(ArchSel {
            core0: Arch::Arm,
            core1: Arch::RiscV,
        });
        assert!(matches!(sys.core0, CpuCore::Arm(_)));
        assert!(matches!(sys.core1, CpuCore::RiscV));
    }

    #[test]
    fn initial_state() {
        let sys = Rp2350System::new();
        assert_eq!(sys.current_tick(), Tick::ZERO);
        assert!(!sys.is_halted());
        assert!(sys.halt_reason().is_none());
    }
}
