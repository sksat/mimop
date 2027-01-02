//! ARMv6-M system control space (B3.3, B3.4) and exception arbitration.
//! The SoC routes PPB accesses and supplies virtual time, the SysTick external
//! reference period in processor ticks, and the SYST_CALIB register value.

use super::nvic::Nvic;
use super::pmsav6::{Access, Pmsa};
use super::systick::{self, Divided, Reference, SysTick};

const MPU_TYPE: u32 = 0xe000_ed90;

/// Optional PMSAv6 register bank and exception stack access policy.
pub trait MpuBank: Default + Clone {
    const PRESENT: bool;
    fn read(&self, offset: u32) -> u32;
    fn write(&mut self, offset: u32, value: u32) -> Result<(), &'static str>;
    fn permits_word(&self, address: u32, access: Access, privileged: bool, negative: bool) -> bool;
}

/// A unit struct preserves the postcard layout of cores without an MPU.
#[derive(Default, Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct NoMpu;
impl MpuBank for NoMpu {
    const PRESENT: bool = false;
    fn read(&self, _: u32) -> u32 {
        0
    }
    fn write(&mut self, _: u32, _: u32) -> Result<(), &'static str> {
        Ok(())
    }
    fn permits_word(&self, _: u32, _: Access, _: bool, _: bool) -> bool {
        true
    }
}
impl<const R: usize> MpuBank for Pmsa<R> {
    const PRESENT: bool = true;
    fn read(&self, offset: u32) -> u32 {
        self.read(offset)
    }
    fn write(&mut self, offset: u32, value: u32) -> Result<(), &'static str> {
        self.write(offset, value).map(|_| ())
    }
    fn permits_word(&self, address: u32, access: Access, privileged: bool, negative: bool) -> bool {
        self.permits(address, 4, access, privileged, negative)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
/// ARMv6-M B1.5 exception identities used by arbitration and vector lookup.
pub enum Exception {
    /// Non-maskable interrupt.
    Nmi,
    /// HardFault exception.
    HardFault,
    /// Supervisor call.
    SvCall,
    /// Deferred system-service exception.
    PendSv,
    /// SysTick interrupt.
    SysTick,
    /// External interrupt number, starting at zero.
    Irq(u8),
}

impl Exception {
    /// Architectural exception number (ARMv6-M B1.5.2).
    pub fn number(self) -> u8 {
        match self {
            Self::Nmi => 2,
            Self::HardFault => 3,
            Self::SvCall => 11,
            Self::PendSv => 14,
            Self::SysTick => 15,
            Self::Irq(n) => n + 16,
        }
    }

    /// Decode an architectural exception number; reserved numbers return None.
    pub fn from_number(n: u8) -> Option<Self> {
        match n {
            2 => Some(Self::Nmi),
            3 => Some(Self::HardFault),
            11 => Some(Self::SvCall),
            14 => Some(Self::PendSv),
            15 => Some(Self::SysTick),
            16..=47 => Some(Self::Irq(n - 16)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
/// ARMv6-M B3.4 SCB pending, active, and programmable priority state.
pub struct Scb {
    pending: u32,
    event: bool,
    active: u32,
    scr: u32,
    svc_priority: u8,
    pendsv_priority: u8,
    systick_priority: u8,
    reset_request: bool,
}

impl Scb {
    /// Test the latched pending bit for a system exception.
    pub fn is_pending(&self, exception: Exception) -> bool {
        self.pending & (1 << exception.number()) != 0
    }

    /// Latch a system exception pending bit until entry or explicit clear.
    pub fn set_pending(&mut self, exception: Exception) {
        if self.scr & 16 != 0 && !self.is_pending(exception) {
            self.event = true;
        }
        self.pending |= 1 << exception.number();
    }

    /// Clear a system exception pending bit.
    pub fn clear_pending(&mut self, exception: Exception) {
        self.pending &= !(1 << exception.number());
    }

    /// Mark an exception active after successful entry.
    pub fn set_active(&mut self, exception: Exception) {
        self.active |= 1 << exception.number();
    }

    /// Clear active state on exception return.
    pub fn clear_active(&mut self, exception: Exception) {
        self.active &= !(1 << exception.number());
    }

    /// Return the system pending bitmap; bit positions are exception numbers.
    pub fn pending(&self) -> u32 {
        self.pending
    }

    /// SCR as software reads it, without the copy that [`Scs::peek`] makes to advance SysTick.
    pub fn scr(&self) -> u32 {
        self.scr
    }

    /// Consume AIRCR.SYSRESETREQ; the SoC decides reset behavior.
    pub fn take_sysreset_request(&mut self) -> bool {
        std::mem::take(&mut self.reset_request)
    }

    /// Return architectural exception priority; NMI and HardFault are negative.
    fn priority(&self, exception: Exception) -> i16 {
        match exception {
            Exception::Nmi => -2,
            Exception::HardFault => -1,
            Exception::SvCall => (self.svc_priority >> 6) as i16,
            Exception::PendSv => (self.pendsv_priority >> 6) as i16,
            Exception::SysTick => (self.systick_priority >> 6) as i16,
            Exception::Irq(_) => 0,
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
/// Per-core ARMv6-M PPB state; the SoC supplies the reference-clock period.
pub struct Scs<const N: usize, M: MpuBank = NoMpu, R = Divided> {
    /// External IRQ state (ARMv6-M B3.4.3).
    pub nvic: Nvic<N>,
    /// System exception state (ARMv6-M B3.4.2).
    pub scb: Scb,
    /// Per-core SysTick state (ARMv6-M B3.3).
    pub systick: SysTick<R>,
    calib: u32,
    mpu: M,
}

impl<const N: usize, M: MpuBank, R: Reference> Scs<N, M, R> {
    pub fn mpu(&self) -> &M {
        &self.mpu
    }

    /// The SoC calls this only after ordinary PPB decode misses. Keeping MPU
    /// decode off the common path preserves instruction counts for PPB traffic.
    pub fn read_mpu(&self, addr: u32) -> Option<u32> {
        let offset = addr.wrapping_sub(MPU_TYPE);
        (M::PRESENT && offset <= 16 && offset & 3 == 0).then(|| self.mpu.read(offset))
    }

    /// As with [Self::read_mpu], call only when [Self::write] returns false.
    pub fn write_mpu(&mut self, addr: u32, value: u32) -> Result<bool, &'static str> {
        let offset = addr.wrapping_sub(MPU_TYPE);
        if !M::PRESENT || offset > 16 || offset & 3 != 0 {
            return Ok(false);
        }
        self.mpu.write(offset, value)?;
        Ok(true)
    }

    #[inline]
    pub fn negative_priority(&self) -> bool {
        let negative = self.scb.active & ((1 << 2) | (1 << 3)) != 0;
        debug_assert_eq!(negative, self.execution_priority(false) < 0);
        negative
    }

    /// Create per-core SCS with the SoC's external reference clock and its SYST_CALIB
    /// register value (ARMv6-M B3.3).
    pub fn new(reference: impl Into<R>, calib: u32) -> Self {
        Self {
            nvic: Nvic::new(),
            scb: Scb::default(),
            systick: SysTick::new(reference),
            calib,
            mpu: M::default(),
        }
    }

    /// Advance SysTick through `now` and latch its interrupt when TICKINT is set.
    pub fn advance(&mut self, now: u64) {
        if self.systick.advance(now) != 0 && self.systick.tickint() {
            self.scb.set_pending(Exception::SysTick);
        }
    }

    /// Return architectural exception priority; NMI and HardFault are negative.
    pub fn priority(&self, exception: Exception) -> i16 {
        match exception {
            Exception::Irq(n) => self.nvic.irq_priority(n) as i16,
            _ => self.scb.priority(exception),
        }
    }

    /// Compute preemption priority from active exceptions and PRIMASK.
    pub fn execution_priority(&self, primask: bool) -> i16 {
        let mut result = 256;
        let mut active = self.scb.active;
        while active != 0 {
            let n = active.trailing_zeros() as u8;
            if let Some(e) = Exception::from_number(n) {
                result = result.min(self.priority(e));
            }
            active &= active - 1;
        }
        let mut active = self.nvic.active();
        while active != 0 {
            let n = active.trailing_zeros() as u8;
            result = result.min(self.priority(Exception::Irq(n)));
            active &= active - 1;
        }
        if primask { result.min(0) } else { result }
    }

    /// Count active system and external exceptions for ExceptionReturn (ARMv6-M B1.5.8).
    pub fn active_exception_count(&self) -> u32 {
        self.scb.active.count_ones() + self.nvic.active().count_ones()
    }

    /// Active state required for Handler return validation (ARMv6-M B1.5.8).
    pub fn is_active(&self, exception: Exception) -> bool {
        match exception {
            Exception::Irq(irq) => self.nvic.is_active(irq),
            _ => self.scb.active & (1 << exception.number()) != 0,
        }
    }

    fn pending_candidate(&self) -> Option<Exception> {
        let mut best = None;
        let mut pending = self.scb.pending;
        while pending != 0 {
            let n = pending.trailing_zeros() as u8;
            if let Some(e) = Exception::from_number(n)
                && best.is_none_or(|b| self.priority(e) < self.priority(b))
            {
                best = Some(e);
            }
            pending &= pending - 1;
        }
        let mut irqs = self.nvic.pending() & self.nvic.enabled() & !self.nvic.active();
        while irqs != 0 {
            let n = irqs.trailing_zeros() as u8;
            let e = Exception::Irq(n);
            if best.is_none_or(|b| self.priority(e) < self.priority(b)) {
                best = Some(e);
            }
            irqs &= irqs - 1;
        }
        best
    }

    /// A pending edge sends an event even if the exception is masked.
    pub fn pending_event(&self) -> bool {
        self.nvic.event || self.scb.event
    }

    pub fn take_pending_event(&mut self) -> bool {
        std::mem::take(&mut self.nvic.event) | std::mem::take(&mut self.scb.event)
    }

    /// Select a pending exception that can preempt under PRIMASK (ARMv6-M B1.5.5).
    pub fn highest_pending(&self, primask: bool) -> Option<Exception> {
        self.pending_candidate()
            .filter(|&e| self.priority(e) < self.execution_priority(primask))
    }

    /// Select a pending wake source using active priority while ignoring PRIMASK.
    pub fn highest_pending_for_wake(&self) -> Option<Exception> {
        self.pending_candidate()
            .filter(|&e| self.priority(e) < self.execution_priority(false))
    }

    // DDI0419 B3.4 reserves these words. RAZ/WI is an emulator compatibility
    // rule for drivers that probe the larger ARMv7-M NVIC arrays.
    fn reserved_nvic_word(addr: u32) -> bool {
        addr & 3 == 0
            && matches!(addr, 0xE000_E104..=0xE000_E13C | 0xE000_E184..=0xE000_E1BC | 0xE000_E204..=0xE000_E23C | 0xE000_E284..=0xE000_E2BC | 0xE000_E300..=0xE000_E33C | 0xE000_E420..=0xE000_E4EC)
    }

    fn read_inner(&self, addr: u32, ipsr: u8) -> Option<u32> {
        let value = match addr {
            // ARMv6-M has no ICTR, but kernels sharing CMSIS NVIC code with
            // v7-M (Tock) read it to size their NVIC scans. RAZ/WI here is an
            // emulator compatibility rule, not an architectural one.
            0xE000_E004 => 0,
            0xE000_ED00 => 0x410C_C601,
            0xE000_ED04 => {
                let mut v = 0;
                for (e, bit) in [
                    (Exception::Nmi, 31),
                    (Exception::PendSv, 28),
                    (Exception::SysTick, 26),
                ] {
                    if self.scb.is_pending(e) {
                        v |= 1 << bit;
                    }
                }
                if self.nvic.pending() != 0 {
                    v |= 1 << 22;
                }
                if let Some(e) = self.pending_candidate() {
                    v |= (e.number() as u32) << 12;
                }
                v | ipsr as u32
            }
            0xE000_ED08 => self.nvic.vtor(),
            0xE000_ED0C => 0xFA05_0000,
            0xE000_ED10 => self.scb.scr,
            0xE000_ED14 => 0x208,
            0xE000_ED1C => (self.scb.svc_priority as u32) << 24,
            0xE000_ED20 => {
                (self.scb.pendsv_priority as u32) << 16 | (self.scb.systick_priority as u32) << 24
            }
            0xE000_ED24 => (self.scb.pending & (1 << 11)) << 4,
            0xE000_E010..=0xE000_E01C if addr & 3 == 0 => {
                if addr == 0xE000_E01C {
                    self.calib
                } else {
                    self.systick.peek(addr - 0xE000_E000)
                }
            }
            _ if Self::reserved_nvic_word(addr) => 0,
            _ => return self.nvic.read_reg(addr),
        };
        Some(value)
    }

    /// Read PPB register with zero IPSR; use `read_with_ipsr` for ICSR.VECTACTIVE.
    pub fn read(&mut self, addr: u32, now: u64) -> Option<u32> {
        self.read_with_ipsr(addr, now, 0)
    }

    /// Read PPB register at `now`, supplying CPU IPSR for ICSR.VECTACTIVE.
    pub fn read_with_ipsr(&mut self, addr: u32, now: u64, ipsr: u8) -> Option<u32> {
        self.advance(now.saturating_sub(1));
        let v = self.read_inner(addr, ipsr);
        if addr == 0xE000_E010 {
            self.systick.read(systick::SYST_CSR);
        }
        v
    }

    /// Read PPB register without side effects and with zero IPSR.
    pub fn peek(&self, addr: u32, now: u64) -> Option<u32> {
        self.peek_with_ipsr(addr, now, 0)
    }

    /// Read without side effects, supplying the CPU IPSR for ICSR.VECTACTIVE.
    pub fn peek_with_ipsr(&self, addr: u32, now: u64, ipsr: u8) -> Option<u32> {
        let mut copy = self.clone();
        copy.advance(now.saturating_sub(1));
        copy.read_inner(addr, ipsr)
    }

    /// Apply a PPB write before the SysTick edge at `now` (ARMv6-M B3.3).
    pub fn write(&mut self, addr: u32, value: u32, now: u64) -> bool {
        self.advance(now.saturating_sub(1));
        match addr {
            0xE000_E004 => {}
            0xE000_E010..=0xE000_E018 if addr & 3 == 0 => {
                self.systick.write_on_tick(addr - 0xE000_E000, value, now)
            }
            0xE000_E01C => {}
            0xE000_ED04 => {
                for (set, clear, e) in [
                    (31, 0, Exception::Nmi),
                    (28, 27, Exception::PendSv),
                    (26, 25, Exception::SysTick),
                ] {
                    if value & (1 << set) != 0 {
                        self.scb.set_pending(e);
                    }
                    if clear != 0 && value & (1 << clear) != 0 {
                        self.scb.clear_pending(e);
                    }
                }
            }
            0xE000_ED08 => {
                self.nvic.write_reg(addr, value);
            }
            0xE000_ED0C => {
                if value >> 16 == 0x05FA && value & 4 != 0 {
                    self.scb.reset_request = true;
                }
            }
            0xE000_ED10 => {
                self.scb.scr = value & 0x16;
                self.nvic.sevonpend = value & 16 != 0;
            }
            // ARM DDI0419 B3.2.8 fixes CCR.STKALIGN and UNALIGN_TRP at one.
            0xE000_ED14 => {}
            0xE000_ED1C => self.scb.svc_priority = (value >> 24) as u8 & 0xC0,
            0xE000_ED20 => {
                self.scb.pendsv_priority = (value >> 16) as u8 & 0xC0;
                self.scb.systick_priority = (value >> 24) as u8 & 0xC0;
            }
            0xE000_ED24 => {
                if value & (1 << 15) != 0 {
                    self.scb.set_pending(Exception::SvCall);
                } else {
                    self.scb.clear_pending(Exception::SvCall);
                }
            }
            _ if Self::reserved_nvic_word(addr) => {}
            _ => return self.nvic.write_reg(addr, value),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_nvic_arrays_are_raz_wi() {
        let mut scs = Scs::<26>::new(125, 0);
        assert!(scs.write(0xE000_E100, 1, 0));
        for (base, count) in [
            (0xE000_E104, 15),
            (0xE000_E184, 15),
            (0xE000_E204, 15),
            (0xE000_E284, 15),
            (0xE000_E300, 16),
            (0xE000_E420, 52),
        ] {
            for addr in (base..base + 4 * count).step_by(4) {
                assert!(scs.write(addr, u32::MAX, 0));
                assert_eq!(scs.read(addr, 0), Some(0));
            }
            for addr in [base + 1, base + 4 * count] {
                assert!(!scs.write(addr, 1, 0));
                assert_eq!(scs.read(addr, 0), None);
            }
        }
        assert_eq!(scs.read(0xE000_E100, 0), Some(1));
    }

    #[test]
    fn ictr_is_raz_wi_compatibility_slot() {
        let mut scs = Scs::<26>::new(125, 0);
        assert_eq!(scs.read(0xE000_E004, 0), Some(0));
        assert!(scs.write(0xE000_E004, u32::MAX, 0));
        assert_eq!(scs.read(0xE000_E004, 0), Some(0));
        assert_eq!(scs.read(0xE000_E008, 0), None);
    }

    #[test]
    fn scb_registers_and_pending_fields() {
        let mut scs = Scs::<26>::new(125, 0);
        assert_eq!(scs.read(0xE000_ED00, 0), Some(0x410C_C601));
        assert_eq!(scs.read(0xE000_ED14, 0), Some(0x208));
        for value in [0, u32::MAX] {
            assert!(scs.write(0xE000_ED14, value, 0));
            assert_eq!(scs.read(0xE000_ED14, 0), Some(0x208));
        }
        scs.write(0xE000_ED04, 1 << 28, 0);
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() & (1 << 28), 1 << 28);
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() >> 12 & 0x1ff, 14);
        scs.write(0xE000_ED04, 1 << 27, 0);
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() & (1 << 28), 0);
        scs.write(0xE000_ED1C, 0xFF00_0000, 0);
        scs.write(0xE000_ED20, 0xFFFF_0000, 0);
        assert_eq!(scs.read(0xE000_ED1C, 0), Some(0xC000_0000));
        assert_eq!(scs.read(0xE000_ED20, 0), Some(0xC0C0_0000));
        scs.write(0xE000_ED0C, 4, 0);
        assert!(!scs.scb.take_sysreset_request());
        scs.write(0xE000_ED0C, 0x05FA_0004, 0);
        assert!(scs.scb.take_sysreset_request());
    }

    #[test]
    fn scb_active_irq_and_svc_state() {
        let mut scs = Scs::<26>::new(125, 0);

        scs.nvic.set_pending(0);
        assert_ne!(scs.read(0xE000_ED04, 0).unwrap() & (1 << 22), 0);
        assert_eq!(scs.read_with_ipsr(0xE000_ED04, 0, 11).unwrap() & 0x3f, 11);
        scs.write(0xE000_ED24, 1 << 15, 0);
        assert_eq!(scs.read(0xE000_ED24, 0), Some(1 << 15));
        scs.write(0xE000_ED24, 0, 0);
        assert_eq!(scs.read(0xE000_ED24, 0), Some(0));
        scs.write(0xE000_ED10, u32::MAX, 0);
        assert_eq!(scs.read(0xE000_ED10, 0), Some(0x16));
    }

    #[test]
    fn systick_lazy_counter_and_software_read() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.write(0xE000_E014, 2, 0);
        scs.write(0xE000_E010, 7, 0);
        assert_eq!(scs.read(0xE000_E018, 2), Some(2));
        assert_eq!(scs.read(0xE000_E018, 4), Some(0));
        assert!(scs.scb.is_pending(Exception::SysTick));
        assert_ne!(scs.peek(0xE000_E010, 4).unwrap() & (1 << 16), 0);
        assert_ne!(scs.read(0xE000_E010, 4).unwrap() & (1 << 16), 0);
        assert_eq!(scs.read(0xE000_E010, 4).unwrap() & (1 << 16), 0);
        scs.write(0xE000_E010, 5, 4);
        assert!(scs.scb.is_pending(Exception::SysTick));
        scs.write(0xE000_ED04, 1 << 25, 4);
        assert!(!scs.scb.is_pending(Exception::SysTick));
        scs.systick.pause(4);
        assert_eq!(scs.read(0xE000_E018, 20), Some(0));
        scs.systick.resume(20);
        assert_eq!(scs.read(0xE000_E018, 22), Some(2));
    }

    #[test]
    fn arbitration_and_primask() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.nvic.write_reg(0xE000_E100, 1);
        scs.nvic.set_pending(0);
        scs.scb.set_pending(Exception::PendSv);
        assert_eq!(scs.highest_pending(false), Some(Exception::PendSv));
        assert_eq!(scs.highest_pending(true), None);
        assert_eq!(scs.highest_pending_for_wake(), Some(Exception::PendSv));
        scs.scb.set_pending(Exception::Nmi);
        assert_eq!(scs.highest_pending(true), Some(Exception::Nmi));
    }

    #[test]
    fn equal_priority_prefers_system_number_and_active_priority_blocks_preemption() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.nvic.write_reg(0xE000_E100, 1);
        scs.nvic.set_pending(0);
        scs.scb.set_pending(Exception::SvCall);
        assert_eq!(scs.highest_pending(false), Some(Exception::SvCall));
        scs.scb.set_active(Exception::HardFault);
        assert_eq!(scs.execution_priority(false), -1);
        assert_eq!(scs.highest_pending(false), None);
        scs.scb.set_pending(Exception::Nmi);
        assert_eq!(scs.highest_pending(false), Some(Exception::Nmi));
    }

    #[test]
    fn svcall_wins_equal_priority_pendsv_tie() {
        let mut scs = Scs::<32>::new(125, 0);
        scs.scb.set_pending(Exception::SvCall);
        scs.scb.set_pending(Exception::PendSv);
        assert_eq!(scs.highest_pending(false), Some(Exception::SvCall));
        assert_eq!(scs.read(0xE000_ED04, 0).unwrap() >> 12 & 0x1ff, 11);
    }

    #[test]
    fn systick_reads_precede_due_tick_edge() {
        let mut scs = Scs::<32>::new(1, 0);
        scs.write(0xE000_E014, 1, 0);
        scs.write(0xE000_E010, 7, 0);
        assert_eq!(scs.read(0xE000_E018, 2), Some(1));
        assert_eq!(scs.peek(0xE000_E010, 2).unwrap() & (1 << 16), 0);
        assert_eq!(scs.read(0xE000_E010, 2).unwrap() & (1 << 16), 0);
        assert!(!scs.scb.is_pending(Exception::SysTick));
        assert_ne!(scs.read(0xE000_E010, 3).unwrap() & (1 << 16), 0);
        assert!(scs.scb.is_pending(Exception::SysTick));
    }

    #[test]
    fn external_edges_and_zero_reload() {
        let mut scs = Scs::<26>::new(4, 0);
        scs.write(0xE000_E014, 2, 0);
        scs.write(0xE000_E010, 3, 0);
        assert_eq!(scs.read(0xE000_E018, 3), Some(0));
        assert_eq!(scs.read(0xE000_E018, 5), Some(2));
        assert_eq!(scs.read(0xE000_E018, 13), Some(0));
        assert!(scs.scb.is_pending(Exception::SysTick));
        scs.write(0xE000_ED04, 1 << 25, 13);
        scs.write(0xE000_E014, 0, 13);
        scs.write(0xE000_E018, 0xFFFF_FFFF, 13);
        assert_eq!(scs.systick.next_fire(), u64::MAX);
        assert_eq!(scs.read(0xE000_E018, 100), Some(0));
        assert!(!scs.scb.is_pending(Exception::SysTick));
    }

    #[test]
    fn counter_write_clears_flag_and_value() {
        let mut scs = Scs::<26>::new(125, 0);
        scs.write(0xE000_E014, 1, 0);
        scs.write(0xE000_E010, 7, 0);
        scs.advance(2);
        assert_ne!(scs.peek(0xE000_E010, 2).unwrap() & (1 << 16), 0);
        scs.write(0xE000_E018, 0xFFFF_FFFF, 2);
        assert_eq!(scs.read(0xE000_E018, 2), Some(0));
        assert_eq!(scs.peek(0xE000_E010, 2).unwrap() & (1 << 16), 0);
    }
}

#[test]
fn mpu_fallback_only() {
    let mut bare = Scs::<26>::new(1, 0);
    let mut scs = Scs::<26, super::pmsav6::Pmsa<8>>::new(1, 0);
    for offset in 0..=40 {
        let a = 0xe000_ed90 + offset;
        let handled = offset <= 16 && offset % 4 == 0;
        assert_eq!(bare.read_mpu(a), None);
        assert_eq!(bare.write_mpu(a, 0), Ok(false));
        assert_eq!(scs.read(a, 0), None);
        assert!(!scs.write(a, 0, 0));
        assert_eq!(scs.read_mpu(a).is_some(), handled);
        assert_eq!(scs.write_mpu(a, 0), Ok(handled));
    }
    assert_eq!(scs.read_mpu(0xe000_ed90), Some(8 << 8));
    assert!(scs.write_mpu(0xe000_ed98, 8).is_err());
}

#[test]
fn no_mpu_preserves_postcard_layout() {
    use mimop::state::variant_bytes;
    let scs = Scs::<32>::new(8, 19_999);
    assert_eq!(
        variant_bytes(&scs).unwrap(),
        variant_bytes(&(&scs.nvic, &scs.scb, &scs.systick, 19_999u32)).unwrap()
    );
}
